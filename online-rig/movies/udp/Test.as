package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
    }
}

import flash.events.DatagramSocketDataEvent;
import flash.net.DatagramSocket;
import flash.utils.ByteArray;
import flash.utils.setTimeout;

// Two datagram sockets in one movie. On the web both live on the datagram proxy.
function bytesOf(text:String):ByteArray
{
    var bytes:ByteArray = new ByteArray();
    bytes.writeUTFBytes(text);
    return bytes;
}

var a:DatagramSocket = new DatagramSocket();
var b:DatagramSocket = new DatagramSocket();
a.bind(27321, "127.0.0.1");
b.bind(27322, "127.0.0.1");
trace("a bound=" + a.bound + " localPort=" + a.localPort);
trace("b bound=" + b.bound + " localPort=" + b.localPort);

var replies:int = 0;
b.addEventListener(DatagramSocketDataEvent.DATA, function(e:DatagramSocketDataEvent):void
{
    var text:String = e.data.readUTFBytes(e.data.bytesAvailable);
    trace("b got '" + text + "' from " + e.srcAddress + ":" + e.srcPort);
    b.send(bytesOf("reply to " + text), 0, 0, e.srcAddress, e.srcPort);
});
a.addEventListener(DatagramSocketDataEvent.DATA, function(e:DatagramSocketDataEvent):void
{
    trace("a got '" + e.data.readUTFBytes(e.data.bytesAvailable) + "' from " + e.srcAddress + ":" + e.srcPort);
    replies++;
    if (replies == 3)
    {
        a.close();
        b.close();
        trace("UDP TEST DONE");
    }
});
a.receive();
b.receive();

// Give the proxy a moment to bind both sockets.
setTimeout(function():void
{
    for (var i:int = 1; i <= 3; i++)
    {
        a.send(bytesOf("hello " + i), 0, 0, "127.0.0.1", 27322);
    }
}, 1000);
