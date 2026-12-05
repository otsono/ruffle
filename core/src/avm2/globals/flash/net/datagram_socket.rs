use crate::avm2::function::FunctionArgs;
use crate::avm2::parameters::ParametersExt;
use crate::avm2::{Activation, Error, Value};
use crate::context::UpdateContext;
use crate::string::AvmString;
use std::net::{IpAddr, SocketAddr};

/// Whether a text is an IP address.
pub fn is_address<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let text = args.get_string(activation, 0).to_utf8_lossy().into_owned();
    Ok(text.parse::<IpAddr>().is_ok().into())
}

/// The address of this machine that datagrams to an address leave from, or
/// null when the backend cannot say.
pub fn route_address<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let text = args.get_string(activation, 0).to_utf8_lossy().into_owned();
    let route = text.parse::<IpAddr>().ok().and_then(|ip| {
        activation
            .context
            .navigator
            .datagram_route(SocketAddr::new(ip, 9))
    });
    Ok(match route {
        Some(route) => AvmString::new_utf8(activation.gc(), route.to_string()).into(),
        None => Value::Null,
    })
}

/// Binds a datagram socket for a `DatagramSocket` object and returns the
/// number the object knows it by, or -1 if it could not be bound.
pub fn open<'gc>(
    activation: &mut Activation<'_, 'gc>,
    this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let this = this.as_object().unwrap();
    let port = args.get_u32(0) as u16;
    let address = args.get_string(activation, 1).to_utf8_lossy().into_owned();
    let Ok(ip) = address.parse::<IpAddr>() else {
        return Ok((-1).into());
    };

    let UpdateContext {
        sockets, navigator, ..
    } = activation.context;
    let id = sockets.bind_datagram(*navigator, this, SocketAddr::new(ip, port));
    Ok(id.map_or(-1, |id| id as i32).into())
}

pub fn start_receiving<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let id = args.get_u32(0) as usize;
    activation.context.sockets.receive_datagrams(id);
    Ok(Value::Undefined)
}

/// Sends part of a ByteArray to an address.
pub fn send_to<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let id = args.get_u32(0) as usize;
    let bytes = args.get_object(activation, 1, "bytes")?;
    let offset = args.get_u32(2) as usize;
    let length = args.get_u32(3) as usize;
    let address = args.get_string(activation, 4).to_utf8_lossy().into_owned();
    let port = args.get_u32(5) as u16;

    let data = match bytes.as_bytearray() {
        Some(bytes) => {
            let all = bytes.bytes();
            let start = offset.min(all.len());
            // A length of zero means everything from the offset on.
            let end = if length == 0 {
                all.len()
            } else {
                (start + length).min(all.len())
            };
            all[start..end].to_vec()
        }
        None => return Ok(Value::Undefined),
    };

    match address.parse::<IpAddr>() {
        Ok(ip) => activation
            .context
            .sockets
            .send_datagram(id, SocketAddr::new(ip, port), data),
        Err(_) => tracing::warn!("DatagramSocket.send: {address} is not an IP address"),
    }
    Ok(Value::Undefined)
}

pub fn shut<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let id = args.get_u32(0) as usize;
    activation.context.sockets.close_datagram(id);
    Ok(Value::Undefined)
}

/// The port a socket is bound to: the one asked for, or the one the system
/// picked once that is known.
pub fn bound_port<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Value<'gc>,
    args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let id = args.get_u32(0) as usize;
    let port = activation.context.sockets.datagram_port(id);
    Ok(i32::from(port).into())
}
