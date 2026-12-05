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

// A fingerprint of each Math function over a sweep of inputs: every bit of every
// result goes into it, so two players that print the same lines compute the same
// numbers. Players that differ would drift apart in a lockstep game.
var output:String = "";

function log(line:String):void
{
    trace(line);
    output += line + "\n";
}

// In AIR, which has no trace log, the output is also sent to a local collector.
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

var bytes:ByteArray = new ByteArray();

function fingerprint(name:String, f:Function, inputs:Array):void
{
    // FNV-1a over the bytes of every result, 32 bits.
    var hash:uint = 0x811c9dc5;
    var differing:int = 0;
    for each (var x:Number in inputs)
    {
        bytes.position = 0;
        bytes.writeDouble(f(x));
        for (var i:int = 0; i < 8; i++)
        {
            hash ^= bytes[i];
            hash = (hash * 0x01000193) & 0xffffffff;
        }
    }
    log(name + ": " + ("0000000" + hash.toString(16)).substr(-8) + " over " + inputs.length + " inputs");
}

function sweep(from:Number, to:Number, count:int):Array
{
    var values:Array = [];
    for (var i:int = 0; i < count; i++)
    {
        values.push(from + (to - from) * i / (count - 1));
    }
    return values;
}

var angles:Array = sweep(-20, 20, 20001);
var unit:Array = sweep(-1, 1, 20001);
var positive:Array = sweep(0.001, 500, 20001);
var wide:Array = sweep(-700, 700, 20001);

fingerprint("sin", Math.sin, angles);
fingerprint("cos", Math.cos, angles);
fingerprint("tan", Math.tan, angles);
fingerprint("asin", Math.asin, unit);
fingerprint("acos", Math.acos, unit);
fingerprint("atan", Math.atan, wide);
fingerprint("atan2(x, 0.37)", function(x:Number):Number { return Math.atan2(x, 0.37); }, wide);
fingerprint("atan2(1.3, x)", function(x:Number):Number { return Math.atan2(1.3, x); }, wide);
fingerprint("sqrt", Math.sqrt, positive);
fingerprint("exp", Math.exp, wide);
fingerprint("log", Math.log, positive);
fingerprint("pow(x, 0.5)", function(x:Number):Number { return Math.pow(x, 0.5); }, positive);
fingerprint("pow(x, 2.7)", function(x:Number):Number { return Math.pow(x, 2.7); }, positive);
fingerprint("pow(1.01, x)", function(x:Number):Number { return Math.pow(1.01, x); }, wide);
fingerprint("pow(x, 3)", function(x:Number):Number { return Math.pow(x, 3); }, wide);
fingerprint("sin of degrees", function(x:Number):Number { return Math.sin(x * Math.PI / 180); }, sweep(-720, 720, 2881));
fingerprint("cos of degrees", function(x:Number):Number { return Math.cos(x * Math.PI / 180); }, sweep(-720, 720, 2881));
log("MATH DONE");
done();
