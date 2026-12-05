package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
    }
}

import flash.events.NetStatusEvent;
import flash.net.GroupSpecifier;
import flash.net.NetConnection;
import flash.net.NetGroup;
import flash.utils.setInterval;
import flash.utils.setTimeout;

// Joins a group on a local RTMFP server and talks to whoever else is in it.
// Every copy of this movie tags its lines with a random name.
var SERVER:String = "rtmfp://127.0.0.1:1935/app";
var name:String = "player-" + (Math.floor(Math.random() * 0xffff) + 0x10000).toString(16).substr(1);
var nc:NetConnection = new NetConnection();
var group:NetGroup = null;
var count:int = 0;

function log(line:String):void
{
    trace("[" + name + "] " + line);
}

function onStatus(e:NetStatusEvent):void
{
    var code:String = e.info.code;
    if (code == "NetGroup.SendTo.Notify")
    {
        log("got " + e.info.message.text + " #" + e.info.message.n);
        return;
    }
    log(code);
    if (code == "NetConnection.Connect.Success")
    {
        var spec:GroupSpecifier = new GroupSpecifier("web-test-room");
        spec.serverChannelEnabled = true;
        spec.routingEnabled = true;
        spec.postingEnabled = true;
        group = new NetGroup(nc, spec.groupspecWithAuthorizations());
        group.addEventListener(NetStatusEvent.NET_STATUS, onStatus);
    }
    else if (code == "NetGroup.Neighbor.Connect")
    {
        log("neighborCount = " + group.neighborCount);
    }
}

nc.addEventListener(NetStatusEvent.NET_STATUS, onStatus);
setTimeout(function():void
{
    nc.connect(SERVER);
}, 200);

// Once a second, say something to every neighbor.
setInterval(function():void
{
    if (group != null && group.neighborCount > 0)
    {
        count++;
        group.sendToAllNeighbors({ text: "hello from " + name, n: count });
    }
}, 1000);
