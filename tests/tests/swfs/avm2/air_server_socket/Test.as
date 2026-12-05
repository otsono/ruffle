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

// A listening socket and a client in one movie, over the loopback address, then the corners:
// what is thrown for which mistake, and what a socket reports in each state.
var ServerSocketClass:Class = getDefinitionByName("flash.net.ServerSocket") as Class;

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

function state(label:String, server:*):void
{
    log(label + ": bound=" + server.bound + " listening=" + server.listening + " localAddress=" + server.localAddress
        + " localPort=" + (server.localPort > 1023 && server.localPort != 27331 ? "(any)" : server.localPort));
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

log("isSupported = " + ServerSocketClass.isSupported);
var server:* = new ServerSocketClass();
state("new", server);
var early:* = new ServerSocketClass();
attempt("listen() before bind", function():* { early.listen(); });
state("after listen() before bind", early);
attempt("bind()", function():* { server.bind(27331, "127.0.0.1"); });
state("bound", server);
attempt("bind() again", function():* { server.bind(27332, "127.0.0.1"); });
attempt("bind to a port in use", function():* { new ServerSocketClass().bind(27331, "127.0.0.1"); });
attempt("bind to port 70000", function():* { new ServerSocketClass().bind(70000); });
attempt("bind to nonsense", function():* { new ServerSocketClass().bind(0, "nonsense"); });
attempt("bind to a null address", function():* { new ServerSocketClass().bind(0, null); });
var any:* = new ServerSocketClass();
attempt("bind to any port", function():* { any.bind(); });
state("bound to any port", any);
attempt("listen()", function():* { server.listen(); });
state("listening", server);
attempt("listen() again", function():* { server.listen(); });
attempt("listen(-1)", function():* { any.listen(-1); });
attempt("listen(5)", function():* { any.listen(5); });

var accepted:Socket = null;
server.addEventListener("connect", function(e:*):void
{
    accepted = e.socket;
    log("server connect: type=" + e.type + " socket is Socket=" + (e.socket is Socket) + " connected=" + accepted.connected
        + " remoteAddress=" + accepted.remoteAddress + " localAddress=" + accepted.localAddress + " localPort=" + accepted.localPort
        + " remotePort is the client's=" + (accepted.remotePort == client.localPort));
    log("server event: " + String(e).replace(/socket=\[object Socket\]/, "socket=[Socket]"));
    accepted.addEventListener("socketData", function(d:*):void
    {
        var text:String = accepted.readUTFBytes(accepted.bytesAvailable);
        log("server got: " + text);
        accepted.writeUTFBytes("reply to " + text);
        accepted.flush();
    });
    accepted.addEventListener("close", function(c:*):void
    {
        log("server side: client closed, connected=" + accepted.connected);
        finish();
    });
});
server.addEventListener("close", function(e:*):void { log("server close event"); });

var client:Socket = new Socket();
client.addEventListener("connect", function(e:*):void
{
    log("client connect: remoteAddress=" + client.remoteAddress + " remotePort=" + client.remotePort);
    client.writeUTFBytes("hello");
    client.flush();
});
client.addEventListener("socketData", function(e:*):void
{
    log("client got: " + client.readUTFBytes(client.bytesAvailable));
    client.close();
    log("client closed");
});
client.addEventListener("ioError", function(e:*):void { log("client ioError"); });
client.connect("127.0.0.1", 27331);

var finished:Boolean = false;
function finish():void
{
    if (finished)
    {
        return;
    }
    finished = true;
    attempt("server.close()", function():* { server.close(); });
    state("closed", server);
    attempt("close() again", function():* { server.close(); });
    attempt("bind() after close", function():* { server.bind(27333, "127.0.0.1"); });
    attempt("listen() after close", function():* { server.listen(); });
    attempt("close one never bound", function():* { new ServerSocketClass().close(); });
    attempt("close the others", function():* { any.close(); early.close(); });
    // nothing listens there any more
    var late:Socket = new Socket();
    late.addEventListener("connect", function(e:*):void { log("late client: connected (unexpected)"); log("TEST DONE"); });
    late.addEventListener("ioError", function(e:*):void { log("late client: ioError"); log("TEST DONE"); });
    late.connect("127.0.0.1", 27331);
}
