package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
    }
}

import flash.events.Event;
import flash.events.ProgressEvent;
import flash.events.ServerSocketConnectEvent;
import flash.net.ServerSocket;
import flash.net.Socket;
import flash.utils.setTimeout;

// A listening socket and a client in one movie. On the web the listening
// socket lives on the server socket proxy, and the client goes through the
// socket proxy.
var server:ServerSocket = new ServerSocket();
server.bind(27341, "127.0.0.1");
server.listen();
trace("server bound=" + server.bound + " listening=" + server.listening + " localPort=" + server.localPort);

server.addEventListener(ServerSocketConnectEvent.CONNECT, function(e:ServerSocketConnectEvent):void
{
    var accepted:Socket = e.socket;
    trace("server: a connection from " + accepted.remoteAddress);
    accepted.addEventListener(ProgressEvent.SOCKET_DATA, function(d:ProgressEvent):void
    {
        var text:String = accepted.readUTFBytes(accepted.bytesAvailable);
        trace("server got '" + text + "'");
        accepted.writeUTFBytes("reply to " + text);
        accepted.flush();
    });
    accepted.addEventListener(Event.CLOSE, function(c:Event):void
    {
        trace("server: the client closed");
        server.close();
        trace("TCP TEST DONE");
    });
});

var client:Socket = new Socket();
client.addEventListener(Event.CONNECT, function(e:Event):void
{
    trace("client connected");
    client.writeUTFBytes("hello");
    client.flush();
});
client.addEventListener(ProgressEvent.SOCKET_DATA, function(e:ProgressEvent):void
{
    trace("client got '" + client.readUTFBytes(client.bytesAvailable) + "'");
    client.close();
});
client.addEventListener("ioError", function(e:Event):void
{
    trace("client ioError");
});

// Give the proxy a moment to bind the listening socket.
setTimeout(function():void
{
    client.connect("127.0.0.1", 27341);
}, 1000);
