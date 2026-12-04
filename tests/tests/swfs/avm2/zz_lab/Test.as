package {
	import flash.display.Sprite;
	public class Test extends Sprite {
		public static var output:String = "";
		public function Test() { run(); }
	}
}
import flash.display.BitmapData;
import flash.display.Sprite;
import flash.geom.Matrix;

function say(line:String):void { trace(line); Test.output += line + "\n"; }
function hex2(v:uint):String { var s:String = v.toString(16); return s.length < 2 ? "0" + s : s; }
function dump(label:String, box:Sprite, w:int, h:int, m:Matrix):void {
	var b:BitmapData = new BitmapData(w, h, true, 0);
	b.draw(box, m);
	say(label);
	for (var y:int = 0; y < h; y++) {
		var row:String = "  ";
		for (var x:int = 0; x < w; x++) { var a:uint = b.getPixel32(x, y) >>> 24; row += (a == 0 ? ".." : hex2(a)) + " "; }
		say(row);
	}
}
// The box is 1059.2 by 183.55 with its corner at (0, 0.05); a quarter opaque, outlined in black a pixel wide.
function at(sx:Number, sy:Number, tx:Number, ty:Number):Matrix { var m:Matrix = new Matrix(sx, 0, 0, sy, tx, ty); return m; }
function run():void {
	var box:Sprite = new Box();
	for each (var t:Array in [[1, 1], [1.2, 1.2], [1.5, 1.5], [1.7, 1.7], [1.95, 1.95], [2, 2], [1.3, 1.8]]) {
		dump("box 8.47 x 5.5 at " + t[0] + ", " + t[1], box, 12, 9, at(0.008, 0.03, t[0], t[1]));
	}
	dump("box 8.47 x 2.75 (short sides)", box, 12, 6, at(0.008, 0.015, 1.3, 1.3));
	dump("box 2.6 x 5.5 (short top)", box, 6, 9, at(0.0025, 0.03, 1.3, 1.3));
	dump("box 21 x 11 where the outline is 1.2 wide", box, 25, 14, at(0.02, 0.06, 1.4, 1.4));   // not thin on y: 1px * .06
	dump("box at 1.4 scale: outline 1.4 wide", box, 16, 7, at(0.008, 0.02, 1.25, 1.25));
}
