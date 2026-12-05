package
{
    import flash.display.Sprite;
    public class Test extends Sprite {}
}

import flash.events.Event;
import flash.net.Socket;
import flash.utils.setTimeout;

function show(label:String, s:Socket):void
{
    trace(label + ": connected=" + s.connected
        + " local=" + s.localAddress + ":" + s.localPort
        + " remote=" + s.remoteAddress + ":" + s.remotePort);
}

var s:Socket = new Socket();
show("new", s);

s.addEventListener(Event.CONNECT, function(e:Event):void {
    show("connect", s);
});

s.addEventListener(Event.CLOSE, function(e:Event):void {
    setTimeout(function():void {
        show("after close", s);
    }, 50);
});

s.connect("127.0.0.1", 8001);
