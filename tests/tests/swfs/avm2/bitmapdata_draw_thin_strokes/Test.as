package {
	import flash.display.Sprite;

	public class Test extends Sprite {
		// Everything traced, kept so the movie can also be read by another movie that loads it.
		public static var output:String = "";

		public function Test() {
			run();
		}
	}
}

import flash.display.BitmapData;
import flash.display.Shape;
import flash.display.Sprite;
import flash.geom.Matrix;

function say(line:String):void {
	trace(line);
	Test.output += line + "\n";
}

// Which pixels were drawn on at all. How opaque a pixel at a corner comes out depends on the
// renderer's antialiasing; which rows and columns a line is on does not.
function show(label:String, clip:Sprite, width:int, height:int, matrix:Matrix):void {
	var bitmap:BitmapData = new BitmapData(width, height, true, 0);
	bitmap.draw(clip, matrix);
	say(label);
	for (var y:int = 0; y < height; y++) {
		var row:String = "  ";
		for (var x:int = 0; x < width; x++) {
			row += (bitmap.getPixel32(x, y) >>> 24) > 0 ? "#" : ".";
		}
		say(row);
	}
}

function run():void {
	// The box is 1059.2 by 183.55, a quarter opaque, with an opaque outline one pixel wide.
	// Around it is an empty area, so that the box is nowhere near the edge of what is drawn.
	var clip:Sprite = new Sprite();
	var room:Shape = new Shape();
	room.graphics.beginFill(0, 0);
	room.graphics.drawRect(-4000, -4000, 9000, 9000);
	clip.addChild(room);
	clip.addChild(new Box());

	// Drawn small, the outline is thinner than a pixel. Each side is then a line one pixel
	// wide on whole pixels, wherever in a pixel the box starts.
	for each (var at:Array in [[1, 1], [1.2, 1.2], [2, 2], [1.3, 1.8], [1.9, 1.4]]) {
		show("8.5 by 5.5 at " + at[0] + ", " + at[1], clip, 12, 9,
			new Matrix(0.008, 0, 0, 0.03, at[0], at[1]));
	}
	// Squashed more one way than the other.
	show("21.2 by 11 at 1.4, 1.4", clip, 25, 14, new Matrix(0.02, 0, 0, 0.06, 1.4, 1.4));
}
