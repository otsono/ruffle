package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
    }
}

import flash.events.Event;
import flash.events.ProgressEvent;
import flash.net.Socket;
import flash.utils.ByteArray;

// The server sends twice, one right after the other: what has arrived by the
// next frame comes as one socketData event.
var socket:Socket = new Socket();

socket.addEventListener(ProgressEvent.SOCKET_DATA, function(event:ProgressEvent):void
{
    var bytes:ByteArray = new ByteArray();
    trace("socketData: bytesLoaded = " + event.bytesLoaded + ", bytesAvailable = " + socket.bytesAvailable);
    socket.readBytes(bytes);
    trace("read " + bytes.length + " bytes, the last is " + bytes[bytes.length - 1]);
});

socket.addEventListener(Event.CLOSE, function(event:Event):void
{
    trace("close");
});

socket.connect("localhost", 8001);
