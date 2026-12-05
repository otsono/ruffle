package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
    }
}

import flash.net.Socket;
import flash.utils.ByteArray;
import flash.utils.getDefinitionByName;
import flash.utils.setTimeout;

// Two datagram sockets in one movie, talking over the loopback address, then the corners:
// what is thrown for which mistake, and what a socket reports in each state.
var DatagramSocketClass:Class = getDefinitionByName("flash.net.DatagramSocket") as Class;

// Every line is traced, and also written to a local collector when one is listening:
// the AIR runtime has no trace log to take the expected output from.
var reportSocket:Socket = new Socket();
var reportQueue:Array = [];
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
try
{
    reportSocket.connect("127.0.0.1", 8012);
}
catch (err:Error)
{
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

// A port the system picked is different every time.
function port(value:int):String
{
    return (value == 0 || (value >= 27311 && value <= 27315)) ? String(value) : "picked";
}

function state(label:String, socket:*):void
{
    log(label + ": bound=" + socket.bound + " connected=" + socket.connected + " localAddress=" + socket.localAddress
        + " localPort=" + port(socket.localPort) + " remoteAddress=" + socket.remoteAddress + " remotePort=" + socket.remotePort);
}

function attempt(label:String, run:Function):void
{
    try
    {
        var result:* = run();
        log(label + ": no error" + (result === undefined ? "" : ", " + result));
    }
    catch (e:Error)
    {
        // the release runtime has no message texts, so only the kind and number are compared
        log(label + ": " + e.name + " #" + e.errorID);
    }
}

function bytesOf(text:String):ByteArray
{
    var bytes:ByteArray = new ByteArray();
    bytes.writeUTFBytes(text);
    return bytes;
}

log("isSupported = " + DatagramSocketClass.isSupported);
var a:* = new DatagramSocketClass();
var b:* = new DatagramSocketClass();
state("a new", a);
var p:* = new DatagramSocketClass();
attempt("receive() before bind", function():* { p.receive(); });
state("after receive() before bind", p);
attempt("then bind()", function():* { p.bind(27315, "127.0.0.1"); });
state("after that bind()", p);
var q:* = new DatagramSocketClass();
attempt("send() before bind, no address", function():* { q.send(bytesOf("x")); });
attempt("send() before bind, with an address", function():* { q.send(bytesOf("x"), 0, 0, "127.0.0.1", 27399); });
state("after send() before bind", q);
attempt("a.bind()", function():* { a.bind(27311, "127.0.0.1"); });
state("a bound", a);
attempt("a.bind() again", function():* { a.bind(27313, "127.0.0.1"); });
state("a after binding again", a);
attempt("b.bind()", function():* { b.bind(27312, "127.0.0.1"); });
state("b bound", b);

var step:int = 0;
b.addEventListener("data", function(e:*):void
{
    var text:String = e.data.readUTFBytes(e.data.bytesAvailable);
    log("b got: type=" + e.type + " srcAddress=" + e.srcAddress + " srcPort=" + port(e.srcPort) + " dstAddress=" + e.dstAddress
        + " dstPort=" + e.dstPort + " length=" + e.data.length + " text=" + text);
    log("b event: " + String(e).replace("srcPort=" + e.srcPort, "srcPort=" + port(e.srcPort)));
    step++;
    if (step == 1)
    {
        // part of a ByteArray: three bytes from the second on
        b.send(bytesOf("-reply-"), 1, 3, e.srcAddress, e.srcPort);
    }
});
a.addEventListener("data", function(e:*):void
{
    log("a got: srcPort=" + e.srcPort + " dstPort=" + e.dstPort + " position=" + e.data.position + " text=" + e.data.readUTFBytes(e.data.bytesAvailable));
    corners();
});
a.addEventListener("ioError", function(e:*):void { log("a ioError: " + e.text); });
b.addEventListener("ioError", function(e:*):void { log("b ioError: " + e.text); });
attempt("a.receive()", function():* { a.receive(); });
attempt("b.receive()", function():* { b.receive(); });
attempt("a.send()", function():* { a.send(bytesOf("hello"), 0, 0, "127.0.0.1", 27312); });

function corners():void
{
    attempt("send with offset past the end", function():* { a.send(bytesOf("abc"), 4, 0, "127.0.0.1", 27312); });
    attempt("send with length past the end", function():* { a.send(bytesOf("abc"), 1, 3, "127.0.0.1", 27312); });
    attempt("send with null bytes", function():* { a.send(null, 0, 0, "127.0.0.1", 27312); });
    attempt("send to a name, not an address", function():* { a.send(bytesOf("abc"), 0, 0, "localhost", 27312); });
    attempt("send to port 0", function():* { a.send(bytesOf("abc"), 0, 0, "127.0.0.1", 0); });
    attempt("send to port 70000", function():* { a.send(bytesOf("abc"), 0, 0, "127.0.0.1", 70000); });
    attempt("bind to port 70000", function():* { new DatagramSocketClass().bind(70000); });
    attempt("bind to a port in use", function():* { new DatagramSocketClass().bind(27312, "127.0.0.1"); });
    attempt("bind to a null address", function():* { new DatagramSocketClass().bind(0, null); });
    attempt("bind to nonsense", function():* { new DatagramSocketClass().bind(0, "nonsense"); });

    var c:* = new DatagramSocketClass();
    attempt("connect before bind", function():* { c.connect("127.0.0.1", 27312); });
    state("c connected", c);
    attempt("connected, send with an address", function():* { c.send(bytesOf("abc"), 0, 0, "127.0.0.1", 27312); });
    attempt("connected, send without one", function():* { c.send(bytesOf("from c")); });
    attempt("connect to port 0", function():* { new DatagramSocketClass().connect("127.0.0.1", 0); });
    attempt("connect to null", function():* { new DatagramSocketClass().connect(null, 5); });

    var d:* = new DatagramSocketClass();
    attempt("d.bind() to any port", function():* { d.bind(); });
    log("d bound to any port: bound=" + d.bound + " localAddress=" + d.localAddress + " port is " + (d.localPort > 1023 ? "above 1023" : String(d.localPort)));

    setTimeout(function():void
    {
        attempt("a.close()", function():* { a.close(); });
        state("a closed", a);
        attempt("a.close() again", function():* { a.close(); });
        attempt("a.send() after close", function():* { a.send(bytesOf("abc"), 0, 0, "127.0.0.1", 27312); });
        attempt("a.bind() after close", function():* { a.bind(27311, "127.0.0.1"); });
        attempt("a.receive() after close", function():* { a.receive(); });
        attempt("close the rest", function():* { b.close(); c.close(); d.close(); p.close(); });
        attempt("close one never bound", function():* { new DatagramSocketClass().close(); });
        log("TEST DONE");
    }, 500);
}
