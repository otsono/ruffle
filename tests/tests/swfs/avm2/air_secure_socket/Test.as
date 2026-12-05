package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
    }
}

import flash.desktop.NativeApplication;
import flash.events.Event;
import flash.events.IOErrorEvent;
import flash.events.ProgressEvent;
import flash.net.SecureSocket;
import flash.net.Socket;

// One request to a web server over TLS, and what the socket says of the
// server's certificate before and after.

// Every line is traced, and also written to a local collector when this runs as an
// installed application: the AIR runtime has no trace log to take the expected output from.
var reportSocket:Socket = new Socket();
var reportQueue:Array = [];
var installed:Boolean = NativeApplication.nativeApplication.applicationID != "";
reportSocket.addEventListener("connect", function(e:*):void
{
    for each (var line:String in reportQueue)
    {
        reportSocket.writeUTFBytes(line + "\n");
    }
    reportQueue = null;
    reportSocket.flush();
});
reportSocket.addEventListener("ioError", function(e:*):void {});
reportSocket.addEventListener("securityError", function(e:*):void {});
if (installed)
{
    reportSocket.connect("127.0.0.1", 8012);
}

function log(line:String):void
{
    trace(line);
    if (reportQueue != null)
    {
        reportQueue.push(line);
    }
    else if (reportSocket.connected)
    {
        reportSocket.writeUTFBytes(line + "\n");
        reportSocket.flush();
    }
}

var HOST:String = "example.com";
var answered:Boolean = false;

log("isSupported = " + SecureSocket.isSupported);
var socket:SecureSocket = new SecureSocket();
log("is a Socket = " + (socket is Socket));
log("new: status = " + socket.serverCertificateStatus + " connected = " + socket.connected);

socket.addEventListener(Event.CONNECT, function(e:Event):void
{
    log("connect: status = " + socket.serverCertificateStatus + " connected = " + socket.connected);
    socket.writeUTFBytes("HEAD / HTTP/1.0\r\nHost: " + HOST + "\r\n\r\n");
    socket.flush();
});
socket.addEventListener(ProgressEvent.SOCKET_DATA, function(e:ProgressEvent):void
{
    var text:String = socket.readUTFBytes(socket.bytesAvailable);
    if (!answered)
    {
        answered = true;
        log("data: " + text.split("\r\n")[0].substr(0, 5));
    }
});
socket.addEventListener(Event.CLOSE, function(e:Event):void
{
    log("close: status = " + socket.serverCertificateStatus + " connected = " + socket.connected);
    log("TEST DONE");
});
socket.addEventListener(IOErrorEvent.IO_ERROR, function(e:IOErrorEvent):void
{
    log("ioError: status = " + socket.serverCertificateStatus);
    log("TEST DONE");
});
socket.connect(HOST, 443);
log("after connect(): status = " + socket.serverCertificateStatus + " connected = " + socket.connected);
