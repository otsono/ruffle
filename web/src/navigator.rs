//! Navigator backend for web
use crate::SocketProxy;
use async_channel::{Receiver, Sender};
use futures_util::future::Either;
use futures_util::{SinkExt, StreamExt, future};
use gloo_net::websocket::{Message, futures::WebSocket};
use js_sys::{Array, Promise, RegExp, Uint8Array};
use ruffle_core::Player;
use ruffle_core::backend::navigator::{
    AcceptedSocket, DatagramEvent, ErrorResponse, NavigationMethod, NavigatorBackend, OwnedFuture,
    Request, SuccessResponse, async_return, create_fetch_error, create_specific_fetch_error,
    get_encoding,
};
use ruffle_core::config::NetworkingAccessMode;
use ruffle_core::indexmap::IndexMap;
use ruffle_core::loader::Error;
use ruffle_core::socket::{ConnectionState, SocketAction, SocketHandle};
use ruffle_core::swf::Encoding;
use std::borrow::Cow;
use std::cell::RefCell;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tracing_subscriber::Registry;
use tracing_subscriber::layer::Layered;
use tracing_wasm::WASMLayer;
use url::{ParseError, Url};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use wasm_streams::readable::ReadableStream;
use web_sys::{
    Blob, BlobPropertyBag, HtmlFormElement, HtmlInputElement, Request as WebRequest,
    RequestCredentials, RequestInit, Response as WebResponse, window,
};

/// The handling mode of links opening a new website.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum OpenUrlMode {
    /// Allow all links to open a new website.
    #[serde(rename = "allow")]
    Allow,

    /// A confirmation dialog opens with every link trying to open a new website.
    #[serde(rename = "confirm")]
    Confirm,

    /// Deny all links to open a new website.
    #[serde(rename = "deny")]
    Deny,
}

pub struct WebNavigatorBackend {
    log_subscriber: Arc<Layered<WASMLayer, Registry>>,
    allow_script_access: bool,
    allow_networking: NetworkingAccessMode,
    upgrade_to_https: bool,
    url_rewrite_rules: Vec<(RegExp, String)>,
    base_url: Option<Url>,
    open_url_mode: OpenUrlMode,
    socket_proxies: Vec<SocketProxy>,
    datagram_proxy: Option<String>,
    server_socket_proxy: Option<String>,
    credential_allow_list: Vec<String>,
    player: Weak<Mutex<Player>>,
}

/// The messages of a datagram socket carried over a WebSocket, as the proxy
/// in `tools/net-proxy` defines them. Each starts with one of these bytes.
mod datagram_proxy {
    use super::*;

    pub const BIND: u8 = 0x01;
    pub const RESOLVE: u8 = 0x02;
    pub const DATAGRAM: u8 = 0x03;
    pub const LISTEN: u8 = 0x04;
    pub const ACCEPTED: u8 = 0x05;
    pub const DATA: u8 = 0x06;
    pub const CLOSED: u8 = 0x07;

    /// Writes an address: its length (4 or 16), the address, and the port.
    pub fn put_address(out: &mut Vec<u8>, address: SocketAddr) {
        match address.ip() {
            IpAddr::V4(ip) => {
                out.push(4);
                out.extend_from_slice(&ip.octets());
            }
            IpAddr::V6(ip) => {
                out.push(16);
                out.extend_from_slice(&ip.octets());
            }
        }
        out.extend_from_slice(&address.port().to_be_bytes());
    }

    /// Reads an address from the start of `data`, returning it and the rest.
    pub fn take_address(data: &[u8]) -> Option<(SocketAddr, &[u8])> {
        let (&len, data) = data.split_first()?;
        let len = usize::from(len);
        if data.len() < len + 2 {
            return None;
        }
        let ip = match len {
            4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(&data[..4]).ok()?)),
            16 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&data[..16]).ok()?)),
            _ => return None,
        };
        let port = u16::from_be_bytes([data[len], data[len + 1]]);
        Some((SocketAddr::new(ip, port), &data[len + 2..]))
    }

    /// Waits for the next binary message that starts with `kind`.
    pub async fn expect(
        ws_read: &mut (
                 impl StreamExt<Item = Result<Message, gloo_net::websocket::WebSocketError>> + Unpin
             ),
        kind: u8,
    ) -> Option<Vec<u8>> {
        loop {
            match ws_read.next().await? {
                Ok(Message::Bytes(data)) if data.first() == Some(&kind) => return Some(data),
                Ok(Message::Bytes(_)) => return None,
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }
}

#[expect(clippy::too_many_arguments)]
impl WebNavigatorBackend {
    pub fn new(
        allow_script_access: bool,
        allow_networking: NetworkingAccessMode,
        upgrade_to_https: bool,
        url_rewrite_rules: Vec<(RegExp, String)>,
        base_url: Option<String>,
        log_subscriber: Arc<Layered<WASMLayer, Registry>>,
        open_url_mode: OpenUrlMode,
        socket_proxies: Vec<SocketProxy>,
        datagram_proxy: Option<String>,
        server_socket_proxy: Option<String>,
        credential_allow_list: Vec<String>,
    ) -> Self {
        let window = web_sys::window().expect("window()");

        // Upgrade to HTTPS takes effect if the current page is hosted on HTTPS.
        let upgrade_to_https =
            upgrade_to_https && window.location().protocol().expect("protocol()") == "https:";

        // Retrieve and parse `document.baseURI`.
        let document_base_uri = || {
            let document = window.document().expect("document()");
            if let Ok(Some(base_uri)) = document.base_uri() {
                return Url::parse(&base_uri).ok();
            }

            None
        };

        let base_url = if let Some(mut base_url) = base_url {
            // Adding trailing slash so `Url::parse` will not drop the last part.
            if !base_url.ends_with('/') {
                base_url.push('/');
            }

            Url::parse(&base_url)
                .ok()
                .or_else(|| document_base_uri().and_then(|base_uri| base_uri.join(&base_url).ok()))
        } else {
            document_base_uri()
        };

        if base_url.is_none() {
            tracing::error!("Could not get base URL for base directory inference.");
        }

        Self {
            allow_script_access,
            allow_networking,
            upgrade_to_https,
            url_rewrite_rules,
            base_url,
            log_subscriber,
            open_url_mode,
            socket_proxies,
            datagram_proxy,
            server_socket_proxy,
            credential_allow_list,
            player: Weak::new(),
        }
    }

    /// We need to set the player after construction because the player is created after the navigator.
    pub fn set_player(&mut self, player: Weak<Mutex<Player>>) {
        self.player = player;
    }

    /// Try to rewrite the URL using URL rewrite rules.
    fn rewrite_url(&self, url: &Url) -> Option<Url> {
        let url_string: js_sys::JsString = url.to_string().into();
        for (regexp, replacement) in &self.url_rewrite_rules {
            if !url_string.search(regexp) >= 0 {
                continue;
            }

            tracing::info!(
                "URL rewrite rule triggered ({:?} -> {}) for URL {}",
                regexp,
                replacement,
                url
            );

            let replaced = url_string.replace_by_pattern(regexp, replacement);
            let replaced = replaced.as_string()?;
            match Url::parse(&replaced) {
                Ok(new_url) => {
                    return Some(new_url);
                }
                // Handle relative rewrite URLs
                Err(ParseError::RelativeUrlWithoutBase) if self.base_url.is_some() => {
                    let base_url = self.base_url.as_ref().expect("condition");
                    match base_url.join(&replaced) {
                        Ok(new_url) => {
                            return Some(new_url);
                        }
                        Err(err) => {
                            tracing::error!(
                                "Rewritten URL (relative) is not valid: {}, {}",
                                replaced,
                                err
                            );
                        }
                    }
                }
                Err(err) => {
                    tracing::error!(
                        "Rewritten URL (absolute) is not valid: {}, {}",
                        replaced,
                        err
                    );
                }
            }
            break;
        }
        None
    }
}

impl WebNavigatorBackend {
    /// Opens a datagram socket on the datagram proxy, bound to `bind`.
    ///
    /// With a host to resolve, [DatagramEvent::Opened] or
    /// [DatagramEvent::Failed] is sent before anything else. Without one,
    /// [DatagramEvent::Opened] reports the bound address, and nothing is
    /// sent if the proxy cannot bind the socket.
    ///
    /// Returns `false` if there is no proxy to open it on.
    fn proxy_datagram_socket(
        &mut self,
        bind: SocketAddr,
        resolve: Option<(String, u16)>,
        outgoing: Receiver<(SocketAddr, Vec<u8>)>,
        events: Sender<DatagramEvent>,
    ) -> bool {
        use datagram_proxy::{BIND, DATAGRAM, RESOLVE, expect, put_address, take_address};

        let Some(proxy_url) = self.datagram_proxy.clone() else {
            tracing::warn!("Missing datagram proxy for a datagram socket");
            return false;
        };
        let ws = match WebSocket::open(&proxy_url) {
            Ok(ws) => ws,
            Err(e) => {
                tracing::error!("Failed to create WebSocket, reason {:?}", e);
                return false;
            }
        };

        let reports_failure = resolve.is_some();
        self.spawn_future(Box::pin(async move {
            let (mut ws_write, mut ws_read) = ws.split();

            let opened = async {
                let mut bind_message = vec![BIND];
                put_address(&mut bind_message, bind);
                ws_write.send(Message::Bytes(bind_message)).await.ok()?;
                let bound = expect(&mut ws_read, BIND).await?;
                let (local, mut rest) = take_address(&bound[1..])?;
                let mut reachable = vec![];
                while let Some((address, after)) = take_address(rest) {
                    reachable.push(address);
                    rest = after;
                }

                let Some((host, port)) = resolve else {
                    let remote = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
                    return Some((remote, vec![local]));
                };
                let mut resolve_message = vec![RESOLVE];
                resolve_message.extend_from_slice(&port.to_be_bytes());
                resolve_message.extend_from_slice(host.as_bytes());
                ws_write.send(Message::Bytes(resolve_message)).await.ok()?;
                let resolved = expect(&mut ws_read, RESOLVE).await?;
                let (remote, _) = take_address(&resolved[1..])?;
                Some((remote, reachable))
            };
            let Some((remote, local)) = opened.await else {
                tracing::warn!("Failed to open a datagram socket on {}", proxy_url);
                if reports_failure {
                    let _ = events.send(DatagramEvent::Failed).await;
                }
                return Ok(());
            };
            if events
                .send(DatagramEvent::Opened { remote, local })
                .await
                .is_err()
            {
                return Ok(());
            }

            loop {
                match future::select(ws_read.next(), std::pin::pin!(outgoing.recv())).await {
                    Either::Left((Some(Ok(Message::Bytes(data))), _)) => {
                        if data.first() != Some(&DATAGRAM) {
                            continue;
                        }
                        if let Some((from, payload)) = take_address(&data[1..]) {
                            let event = DatagramEvent::Received {
                                from,
                                data: payload.to_vec(),
                            };
                            if events.send(event).await.is_err() {
                                break;
                            }
                        }
                    }
                    Either::Left((Some(Ok(_)), _)) => {}
                    Either::Right((Ok((to, payload)), _)) => {
                        let mut message = vec![DATAGRAM];
                        put_address(&mut message, to);
                        message.extend_from_slice(&payload);
                        if ws_write.send(Message::Bytes(message)).await.is_err() {
                            break;
                        }
                    }
                    // The proxy closed the WebSocket, or the socket was closed.
                    _ => break,
                }
            }

            let ws = ws_write
                .reunite(ws_read)
                .expect("both originate from the same websocket");
            let _ = ws.close(None, None);
            Ok(())
        }));
        true
    }
}

impl NavigatorBackend for WebNavigatorBackend {
    fn navigate_to_url(
        &self,
        url: &str,
        target: &str,
        vars_method: Option<(NavigationMethod, IndexMap<String, String>)>,
    ) {
        // If the URL is empty, ignore the request.
        if url.is_empty() {
            return;
        }

        let url = match self.resolve_url(url) {
            Ok(url) => url,
            Err(e) => {
                tracing::error!(
                    "Could not parse URL because of {}, the corrupt URL was: {}",
                    e,
                    url
                );
                return;
            }
        };

        // If `allowNetworking` is set to `internal` or `none`, block all `navigate_to_url` calls.
        if self.allow_networking != NetworkingAccessMode::All {
            tracing::warn!("SWF tried to open a URL, but opening URLs is not allowed");
            return;
        }

        // If `allowScriptAccess` is disabled, reject the `javascript:` scheme.
        // Also reject any attempt to open a URL when `target` is a keyword that affects the current tab.
        if !self.allow_script_access {
            if url.scheme() == "javascript" {
                tracing::warn!("SWF tried to run a script, but script access is not allowed");
                return;
            } else {
                match target.to_lowercase().as_str() {
                    "_parent" | "_self" | "_top" | "" => {
                        tracing::warn!(
                            "SWF tried to open a URL, but opening URLs in the current tab is prevented by script access"
                        );
                        return;
                    }
                    _ => (),
                }
            }
        }

        let window = window().expect("window()");

        if url.scheme() != "javascript" {
            if self.open_url_mode == OpenUrlMode::Confirm {
                let message = format!("The SWF file wants to open the website {}", url);
                // TODO: Add a checkbox with a GUI toolkit
                let confirm = window
                    .confirm_with_message(&message)
                    .expect("confirm_with_message()");
                if !confirm {
                    tracing::info!(
                        "SWF tried to open a website, but the user declined the request"
                    );
                    return;
                }
            } else if self.open_url_mode == OpenUrlMode::Deny {
                tracing::warn!("SWF tried to open a website, but opening a website is not allowed");
                return;
            }
            // If the user confirmed or if in `Allow` mode, open the website.
        }

        // TODO: Should we return a result for failed opens? Does Flash care?
        match vars_method {
            Some((navmethod, formvars)) => {
                let document = window.document().expect("document()");
                let body = match document.body() {
                    Some(body) => body,
                    None => return,
                };

                let form: HtmlFormElement = document
                    .create_element("form")
                    .expect("create_element() must succeed")
                    .dyn_into()
                    .expect("create_element(\"form\") didn't give us a form");

                form.set_method(&navmethod.to_string());
                form.set_action(url.as_str());

                if !target.is_empty() {
                    form.set_target(target);
                }

                if navmethod == NavigationMethod::Get {
                    // Browsers will clobber any query string with "the whole form input", so we need to re-add them here
                    for (key, value) in url.query_pairs() {
                        let hidden: HtmlInputElement = document
                            .create_element("input")
                            .expect("create_element() must succeed")
                            .dyn_into()
                            .expect("create_element(\"input\") didn't give us an input");

                        hidden.set_type("hidden");
                        hidden.set_name(&key);
                        hidden.set_value(&value);

                        let _ = form.append_child(&hidden);
                    }
                }

                for (key, value) in formvars {
                    let hidden: HtmlInputElement = document
                        .create_element("input")
                        .expect("create_element() must succeed")
                        .dyn_into()
                        .expect("create_element(\"input\") didn't give us an input");

                    hidden.set_type("hidden");
                    hidden.set_name(&key);
                    hidden.set_value(&value);

                    let _ = form.append_child(&hidden);
                }

                let _ = body.append_child(&form);
                let _ = form.submit();
            }
            None => {
                if target.is_empty() {
                    let _ = window.location().assign(url.as_str());
                } else {
                    let _ = window.open_with_url_and_target(url.as_str(), target);
                }
            }
        };
    }

    fn fetch(&self, request: Request) -> OwnedFuture<Box<dyn SuccessResponse>, ErrorResponse> {
        let url = match self.resolve_url(request.url()) {
            Ok(url) => url,
            Err(e) => {
                return async_return(Err(create_fetch_error(request.url(), e)));
            }
        };

        let credentials = if let Some(host) = url.host_str() {
            if self
                .credential_allow_list
                .iter()
                .any(|allowed| allowed == &format!("{}://{}", url.scheme(), host))
            {
                RequestCredentials::Include
            } else {
                RequestCredentials::SameOrigin
            }
        } else {
            RequestCredentials::SameOrigin
        };

        Box::pin(async move {
            let init = RequestInit::new();

            init.set_method(&request.method().to_string());
            init.set_credentials(credentials);

            if let Some((data, mime)) = request.body() {
                let options = BlobPropertyBag::new();
                options.set_type(mime);
                let blob = Blob::new_with_buffer_source_sequence_and_options(
                    &Array::from_iter([Uint8Array::from(data.as_slice()).buffer()]),
                    &options,
                )
                .map_err(|_| ErrorResponse {
                    url: url.to_string(),
                    error: Error::FetchError("Got JS error".to_string()),
                })?
                .dyn_into()
                .map_err(|_| ErrorResponse {
                    url: url.to_string(),
                    error: Error::FetchError("Got JS error".to_string()),
                })?;

                init.set_body(&blob);
            }

            let web_request = match WebRequest::new_with_str_and_init(url.as_str(), &init) {
                Ok(web_request) => web_request,
                Err(_) => {
                    return Err(create_specific_fetch_error(
                        "Unable to create request for",
                        url.as_str(),
                        "",
                    ));
                }
            };

            let headers = web_request.headers();

            for (header_name, header_val) in request.headers() {
                headers
                    .set(header_name, header_val)
                    .map_err(|_| ErrorResponse {
                        url: url.to_string(),
                        error: Error::FetchError("Got JS error".to_string()),
                    })?;
            }

            let window = web_sys::window().expect("window()");
            let fetchval = JsFuture::from(window.fetch_with_request(&web_request))
                .await
                .map_err(|_| {
                    if url.scheme() == "file" {
                        create_specific_fetch_error(
                            "WASM target can't fetch local URL",
                            url.as_str(),
                            "",
                        )
                    } else {
                        ErrorResponse {
                            url: url.to_string(),
                            error: Error::FetchError("Got JS error".to_string()),
                        }
                    }
                })?;

            let response: WebResponse = fetchval.dyn_into().map_err(|_| ErrorResponse {
                url: url.to_string(),
                error: Error::FetchError("Fetch result wasn't a WebResponse".to_string()),
            })?;
            let url = response.url();
            let status = response.status();
            let redirected = response.redirected();
            if !response.ok() {
                let error = Error::HttpNotOk(
                    format!("Got {}", response.status_text()),
                    status,
                    redirected,
                    0,
                );
                return Err(ErrorResponse { url, error });
            }

            let wrapper: Box<dyn SuccessResponse> = Box::new(WebResponseWrapper {
                rewritten_url: None,
                response,
                body_stream: None,
            });

            Ok(wrapper)
        })
    }

    fn resolve_url(&self, url: &str) -> Result<Url, ParseError> {
        if let Some(base_url) = &self.base_url {
            match base_url.join(url) {
                Ok(full_url) => Ok(self.pre_process_url(full_url)),
                Err(error) => Err(error),
            }
        } else {
            match Url::parse(url) {
                Ok(parsed_url) => Ok(self.pre_process_url(parsed_url)),
                Err(error) => Err(error),
            }
        }
    }

    fn spawn_future(&mut self, future: OwnedFuture<(), Error>) {
        let subscriber = self.log_subscriber.clone();
        let player = self.player.clone();

        spawn_local(async move {
            let _subscriber = tracing::subscriber::set_default(subscriber.clone());
            if player
                .upgrade()
                .expect("Called spawn_future after player was dropped")
                .try_lock()
                .is_err()
            {
                // The player is locked - this can occur due to 'wasm-bindgen-futures' using
                // 'queueMicroTask', which may result in one of our future's getting polled
                // while we're still inside of our 'requestAnimationFrame' callback (e.g.
                // when we call into javascript).
                //
                // When this happens, we 'reschedule' this future by waiting for a 'setTimeout'
                // callback to be resolved. This will cause our future to get woken up from
                // inside the 'setTimeout' JavaScript task (which is a new top-level call stack),
                // outside of the 'requestAnimationFrame' callback, which will allow us to lock
                // the Player.
                let promise = Promise::new(&mut |resolve, _reject| {
                    web_sys::window()
                        .expect("window")
                        .set_timeout_with_callback(&resolve)
                        .expect("Failed to call setTimeout with dummy promise");
                });
                let _ = JsFuture::from(promise).await;
            }
            if let Err(e) = future.await {
                tracing::error!("Asynchronous error occurred: {}", e);
            }
        })
    }

    fn pre_process_url(&self, mut url: Url) -> Url {
        if let Some(rewritten_url) = self.rewrite_url(&url) {
            url = rewritten_url;
        }

        if self.upgrade_to_https && url.scheme() == "http" && url.set_scheme("https").is_err() {
            tracing::error!("Url::set_scheme failed on: {}", url);
        }

        url
    }

    fn open_datagram_socket(
        &mut self,
        host: String,
        port: u16,
        outgoing: Receiver<(SocketAddr, Vec<u8>)>,
        events: Sender<DatagramEvent>,
    ) {
        let any = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
        if !self.proxy_datagram_socket(any, Some((host, port)), outgoing, events.clone()) {
            let _ = events.try_send(DatagramEvent::Failed);
        }
    }

    fn bind_datagram_socket(
        &mut self,
        address: SocketAddr,
        outgoing: Receiver<(SocketAddr, Vec<u8>)>,
        events: Sender<DatagramEvent>,
    ) -> Option<SocketAddr> {
        // NOTE: The proxy binds the socket asynchronously, so the address that
        // was asked for is returned. The proxy reports the bound one later.
        self.proxy_datagram_socket(address, None, outgoing, events)
            .then_some(address)
    }

    fn bind_server_socket(
        &mut self,
        address: SocketAddr,
        start: Receiver<i32>,
        connections: Sender<AcceptedSocket>,
    ) -> Option<SocketAddr> {
        use datagram_proxy::{
            ACCEPTED, BIND, CLOSED, DATA, LISTEN, expect, put_address, take_address,
        };

        /// What the tasks of a listening socket report to its main loop.
        enum Report {
            FromProxy(Option<Vec<u8>>),
            /// The movie started listening, or closed the socket.
            Start(bool),
            /// Data the movie wrote to a connection, or `None` if it closed it.
            FromMovie(u32, Option<Vec<u8>>),
        }

        let Some(proxy_url) = self.server_socket_proxy.clone() else {
            tracing::warn!("Missing server socket proxy for a listening socket");
            return None;
        };
        let ws = WebSocket::open(&proxy_url)
            .inspect_err(|e| tracing::error!("Failed to create WebSocket, reason {:?}", e))
            .ok()?;

        self.spawn_future(Box::pin(async move {
            let (mut ws_write, mut ws_read) = ws.split();
            let mut bind_message = vec![BIND];
            put_address(&mut bind_message, address);
            let bound = match ws_write.send(Message::Bytes(bind_message)).await {
                Ok(()) => expect(&mut ws_read, BIND).await,
                Err(_) => None,
            };
            if bound.is_none() {
                tracing::warn!("Failed to bind a listening socket on {}", proxy_url);
                return Ok(());
            }

            let (reports, incoming_reports) = async_channel::unbounded();
            let from_proxy = reports.clone();
            spawn_local(async move {
                while let Some(message) = ws_read.next().await {
                    match message {
                        Ok(Message::Bytes(data)) => {
                            if from_proxy
                                .send(Report::FromProxy(Some(data)))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
                let _ = from_proxy.send(Report::FromProxy(None)).await;
            });
            let from_start = reports.clone();
            spawn_local(async move {
                while start.recv().await.is_ok() {
                    if from_start.send(Report::Start(true)).await.is_err() {
                        return;
                    }
                }
                let _ = from_start.send(Report::Start(false)).await;
            });

            // The sender of what each connection receives. Dropping one tells
            // the movie that the connection was closed.
            let mut open: std::collections::HashMap<u32, Sender<Vec<u8>>> = Default::default();
            while let Ok(report) = incoming_reports.recv().await {
                let message = match report {
                    Report::Start(true) => vec![LISTEN],
                    Report::Start(false) | Report::FromProxy(None) => break,
                    Report::FromMovie(id, data) => {
                        if !open.contains_key(&id) {
                            continue;
                        }
                        let mut message = vec![if data.is_some() { DATA } else { CLOSED }];
                        message.extend_from_slice(&id.to_be_bytes());
                        match data {
                            Some(data) => message.extend_from_slice(&data),
                            None => {
                                open.remove(&id);
                            }
                        }
                        message
                    }
                    Report::FromProxy(Some(data)) => {
                        let id = data
                            .get(1..5)
                            .and_then(|id| <[u8; 4]>::try_from(id).ok())
                            .map(u32::from_be_bytes);
                        match (data.first(), id) {
                            (Some(&ACCEPTED), Some(id)) => {
                                let addresses = take_address(&data[5..])
                                    .and_then(|(local, rest)| Some((local, take_address(rest)?.0)));
                                let Some((local, remote)) = addresses else {
                                    continue;
                                };
                                let (outgoing, from_movie) = async_channel::unbounded();
                                let (to_movie, incoming) = async_channel::unbounded();
                                open.insert(id, to_movie);
                                let accepted = AcceptedSocket {
                                    local,
                                    remote,
                                    outgoing,
                                    incoming,
                                };
                                if connections.send(accepted).await.is_err() {
                                    break;
                                }
                                let reports = reports.clone();
                                spawn_local(async move {
                                    while let Ok(data) = from_movie.recv().await {
                                        let report = Report::FromMovie(id, Some(data));
                                        if reports.send(report).await.is_err() {
                                            return;
                                        }
                                    }
                                    let _ = reports.send(Report::FromMovie(id, None)).await;
                                });
                            }
                            (Some(&DATA), Some(id)) => {
                                if let Some(to_movie) = open.get(&id) {
                                    let _ = to_movie.send(data[5..].to_vec()).await;
                                }
                            }
                            (Some(&CLOSED), Some(id)) => {
                                open.remove(&id);
                            }
                            _ => {}
                        }
                        continue;
                    }
                };
                if ws_write.send(Message::Bytes(message)).await.is_err() {
                    break;
                }
            }
            let _ = ws_write.close().await;
            Ok(())
        }));

        // NOTE: The proxy binds the socket asynchronously, so the address that
        // was asked for is returned.
        Some(address)
    }

    fn connect_socket(
        &mut self,
        host: String,
        port: u16,
        // NOTE: WebSocket does not allow specifying a timeout, so this goes unused.
        _timeout: Duration,
        // NOTE: The proxy is the one that talks to the server, so TLS is up to it.
        _secure: bool,
        handle: SocketHandle,
        receiver: Receiver<Vec<u8>>,
        sender: Sender<SocketAction>,
    ) {
        let Some(proxy) = self
            .socket_proxies
            .iter()
            .find(|x| x.host == host && x.port == port)
        else {
            tracing::warn!("Missing WebSocket proxy for host {}, port {}", host, port);
            sender
                .try_send(SocketAction::Connect(handle, ConnectionState::Failed))
                .expect("working channel send");
            return;
        };

        tracing::info!("Connecting to {}", proxy.proxy_url);

        let ws = match WebSocket::open(&proxy.proxy_url) {
            Ok(x) => x,
            Err(e) => {
                tracing::error!("Failed to create WebSocket, reason {:?}", e);
                sender
                    .try_send(SocketAction::Connect(handle, ConnectionState::Failed))
                    .expect("working channel send");
                return;
            }
        };

        let (mut ws_write, mut ws_read) = ws.split();
        sender
            .try_send(SocketAction::Connect(handle, ConnectionState::Connected))
            .expect("working channel send");

        self.spawn_future(Box::pin(async move {
            loop {
                match future::select(ws_read.next(), std::pin::pin!(receiver.recv())).await {
                    // Handle incoming messages.
                    Either::Left((Some(msg), _)) => match msg {
                        Ok(Message::Bytes(buf)) => sender
                            .try_send(SocketAction::Data(handle, buf))
                            .expect("working channel send"),
                        Ok(_) => tracing::warn!("Server sent an unexpected text message"),
                        Err(_) => {
                            sender
                                .try_send(SocketAction::Close(handle))
                                .expect("working channel send");
                            break;
                        }
                    },
                    // Handle outgoing messages.
                    Either::Right((Ok(msg), _)) => {
                        if let Err(e) = ws_write.send(Message::Bytes(msg)).await {
                            tracing::warn!("Failed to send message to WebSocket {}", e);
                            sender
                                .try_send(SocketAction::Close(handle))
                                .expect("working channel send");
                        }
                    }
                    // The connection was closed.
                    _ => break,
                };
            }

            let ws = ws_write
                .reunite(ws_read)
                .expect("both originate from the same websocket");
            let _ = ws.close(None, None);

            Ok(())
        }));
    }
}

struct WebResponseWrapper {
    rewritten_url: Option<String>,
    response: WebResponse,
    body_stream: Option<Rc<RefCell<ReadableStream>>>,
}

impl SuccessResponse for WebResponseWrapper {
    fn url(&self) -> Cow<'_, str> {
        self.rewritten_url
            .as_ref()
            .map(|url| Cow::<'_, str>::Borrowed(url))
            .unwrap_or_else(|| Cow::Owned(self.response.url()))
    }

    fn set_url(&mut self, url: String) {
        self.rewritten_url = Some(url);
    }

    fn body(self: Box<Self>) -> OwnedFuture<Vec<u8>, Error> {
        Box::pin(async move {
            let body = JsFuture::from(
                self.response
                    .array_buffer()
                    .map_err(|_| Error::FetchError("Got JS error".to_string()))?,
            )
            .await
            .map_err(|_| {
                Error::FetchError("Could not allocate array buffer for response".to_string())
            })?
            .dyn_into()
            .map_err(|_| {
                Error::FetchError("array_buffer result wasn't an ArrayBuffer".to_string())
            })?;
            let body = Uint8Array::new(&body).to_vec();

            Ok(body)
        })
    }

    fn text_encoding(&self) -> Option<&'static Encoding> {
        if let Ok(Some(content_type)) = self.response.headers().get("Content-Type") {
            get_encoding(&content_type)
        } else {
            None
        }
    }

    fn status(&self) -> u16 {
        self.response.status()
    }

    fn redirected(&self) -> bool {
        self.response.redirected()
    }

    #[expect(clippy::await_holding_refcell_ref)]
    fn next_chunk(&mut self) -> OwnedFuture<Option<Vec<u8>>, Error> {
        if self.body_stream.is_none() {
            let body = self.response.body();
            if body.is_none() {
                return Box::pin(async move { Ok(None) });
            }

            self.body_stream = Some(Rc::new(RefCell::new(ReadableStream::from_raw(
                body.expect("body").unchecked_into(),
            ))));
        }

        let body_stream = self.body_stream.clone().expect("web body stream");
        Box::pin(async move {
            let read_lock = body_stream.try_borrow_mut();
            if read_lock.is_err() {
                return Err(Error::FetchError(
                    "Concurrent read operations on the same stream are not supported.".to_string(),
                ));
            }

            let mut read_lock = read_lock.expect("web response reader");
            let mut body_reader = read_lock.get_reader();

            let chunk = body_reader.read();
            match chunk.await {
                Ok(Some(chunk)) => Ok(Some(Uint8Array::new(&chunk).to_vec())),
                Ok(None) => Ok(None),
                Err(_) => Err(Error::FetchError("Cannot read next chunk".to_string())), //TODO: JsValue to string?!
            }
        })
    }

    fn expected_length(&self) -> Result<Option<u64>, Error> {
        let length = self
            .response
            .headers()
            .get("Content-Length")
            .map_err(|js_err| {
                Error::FetchError(
                    (js_err + JsValue::from(""))
                        .as_string()
                        .expect("JavaScript String addition to yield String"),
                )
            })?;

        if let Some(length) = length {
            Ok(Some(length.parse::<u64>()?))
        } else {
            Ok(None)
        }
    }
}
