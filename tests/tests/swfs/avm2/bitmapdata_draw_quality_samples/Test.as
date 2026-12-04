package {
    import flash.display.BitmapData;
    import flash.display.Shape;
    import flash.display.Sprite;

    public class Test extends Sprite {
        // What was traced, for reading the result back from another movie.
        public static var output:String = "";

        public function Test() {
            // Boxes whose edges are quarters of a pixel into a pixel.
            for each (var quality:String in ["high", "best"]) {
                box(quality, 1, 1, 4, 3);
                box(quality, 1.25, 1, 4.5, 3);
                box(quality, 1.75, 1.5, 4.25, 3.75);
                box(quality, 2.5, 2.25, 2.75, 2.5);
            }
        }

        private function box(quality:String, left:Number, top:Number, right:Number, bottom:Number):void {
            var shape:Shape = new Shape();
            shape.graphics.beginFill(0xFF0000);
            shape.graphics.drawRect(left, top, right - left, bottom - top);
            shape.graphics.endFill();

            var bitmap:BitmapData = new BitmapData(6, 5, true, 0);
            bitmap.drawWithQuality(shape, null, null, null, null, false, quality);

            log(quality + ": " + [left, top, right, bottom].join(", "));
            for (var y:int = 0; y < bitmap.height; y++) {
                var row:String = " ";
                for (var x:int = 0; x < bitmap.width; x++) {
                    var alpha:String = (bitmap.getPixel32(x, y) >>> 24).toString(16);
                    row += " " + (alpha.length < 2 ? "0" : "") + alpha;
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
