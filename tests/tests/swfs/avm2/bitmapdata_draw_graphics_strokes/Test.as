package {
    import flash.display.BitmapData;
    import flash.display.Shape;
    import flash.display.Sprite;

    public class Test extends Sprite {
        // What was traced, for reading the result back from another movie.
        public static var output:String = "";

        public function Test() {
            // The thickness of a stroke, and the points that it goes through.
            var strokes:Array = [
                [0, [1, 2, 13, 5]],
                [0, [1, 5, 13, 2]],
                [0, [13, 2, 1, 5]],
                [0, [1, 1, 13, 13]],
                [0, [1, 13, 13, 1]],
                [0, [1, 2, 13, 2.5]],
                [0, [1, 2.2, 13, 3.4]],
                [0, [1, 7, 13, 8]],
                [0, [1, 2, 13, 2]],
                [0, [1, 2.5, 13, 2.5]],
                [0, [1, 2.75, 13, 2.75]],
                [0, [3, 1, 3, 13]],
                [0, [3.5, 1, 3.5, 13]],
                [0, [1, 3, 3, 3]],
                [0, [1, 2, 7, 3.5, 13, 5]],
                [0, [1, 2, 7, 2, 13, 2]],
                [0, [1, 2, 9, 2, 9, 12]],
                [0, [1, 2, 4, 2.75]],
                [0, [1, 2, 3, 2.5]],
                [0, [5, 5, 5.5, 5.25]],
                [1, [4, 8, 12, 8]],
                [1, [4, 8.5, 12, 8.5]],
                [1, [8, 4, 8, 12]],
                [1, [3, 7, 13, 9]],
                [1, [5, 5, 11, 11]],
                [1, [4, 5, 12, 5, 12, 12]]
            ];
            for each (var stroke:Array in strokes) {
                draw(stroke[0], stroke[1]);
            }
        }

        private function draw(thickness:Number, points:Array):void {
            var shape:Shape = new Shape();
            shape.graphics.lineStyle(thickness, 0xFF0000);
            shape.graphics.moveTo(points[0], points[1]);
            for (var i:int = 2; i < points.length; i += 2) {
                shape.graphics.lineTo(points[i], points[i + 1]);
            }

            var bitmap:BitmapData = new BitmapData(16, 16, true, 0);
            bitmap.drawWithQuality(shape, null, null, null, null, false, "best");

            log("thickness " + thickness + " through " + points.join(", "));
            for (var y:int = 0; y < bitmap.height; y++) {
                var row:String = " ";
                for (var x:int = 0; x < bitmap.width; x++) {
                    var alpha:uint = bitmap.getPixel32(x, y) >>> 24;
                    row += " " + (alpha == 0 ? ".." : (alpha < 16 ? "0" : "") + alpha.toString(16));
                }
                log(row);
            }
        }

        private function log(line:String):void {
            output += line + "\n";
            trace(line);
        }
    }
}
