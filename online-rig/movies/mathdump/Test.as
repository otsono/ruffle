package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
    }
}

import flash.desktop.NativeApplication;
import flash.net.Socket;
import flash.utils.ByteArray;

// Every result of each Math function over a sweep of inputs, as the hexadecimal
// bytes of the Numbers, for comparing players bit by bit.
var output:String = "";

function log(line:String):void
{
    trace(line);
    output += line + "\n";
}

function done():void
{
    var installed:Boolean = false;
    try
    {
        installed = NativeApplication.nativeApplication.applicationID != "";
    }
    catch (e:Error)
    {
    }
    if (!installed)
    {
        return;
    }
    var collector:Socket = new Socket();
    collector.addEventListener("connect", function(e:*):void
    {
        collector.writeUTFBytes(output + "TEST DONE\n");
        collector.flush();
    });
    collector.addEventListener("ioError", function(e:*):void {});
    collector.connect("127.0.0.1", 8012);
}

var HEX:String = "0123456789abcdef";

function dump(name:String, f:Function, from:Number, to:Number, count:int):void
{
    var bytes:ByteArray = new ByteArray();
    for (var i:int = 0; i < count; i++)
    {
        bytes.writeDouble(f(from + (to - from) * i / (count - 1)));
    }
    var parts:Array = [];
    for (var j:uint = 0; j < bytes.length; j++)
    {
        var b:int = bytes[j];
        parts.push(HEX.charAt(b >> 4) + HEX.charAt(b & 15));
    }
    log(name + " " + from + " " + to + " " + count + " " + parts.join(""));
}

var N:int = 4001;
dump("sin", Math.sin, -20, 20, N);
dump("cos", Math.cos, -20, 20, N);
dump("tan", Math.tan, -20, 20, N);
dump("asin", Math.asin, -1, 1, N);
dump("acos", Math.acos, -1, 1, N);
dump("atan", Math.atan, -700, 700, N);
dump("atan2a", function(x:Number):Number { return Math.atan2(x, 0.37); }, -700, 700, N);
dump("atan2b", function(x:Number):Number { return Math.atan2(1.3, x); }, -700, 700, N);
dump("exp", Math.exp, -700, 700, N);
dump("log", Math.log, 0.001, 500, N);
dump("powa", function(x:Number):Number { return Math.pow(x, 0.5); }, 0.001, 500, N);
dump("powb", function(x:Number):Number { return Math.pow(x, 2.7); }, 0.001, 500, N);
dump("powc", function(x:Number):Number { return Math.pow(1.01, x); }, -700, 700, N);
dump("sinbig", Math.sin, -1e6, 1e6, N);
dump("cosbig", Math.cos, -1e6, 1e6, N);
dump("sinsmall", Math.sin, -0.01, 0.01, N);
log("DUMP DONE");
done();
