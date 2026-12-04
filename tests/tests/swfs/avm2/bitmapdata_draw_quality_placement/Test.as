package {
    import flash.display.BitmapData;
    import flash.display.Shape;
    import flash.display.Sprite;
    import flash.geom.Matrix;

    public class Test extends Sprite {
        // What was traced, for reading the result back from another movie.
        public static var output:String = "";

        public function Test() {
            var offsets:Array = [0, 0.1, 0.15, 0.3, 0.45, 0.6, 0.8, 0.95];
            var offset:Number;

            log("# Shapes");
            draw([1, 1, 13, 1, 1, 5]);
            draw([1, 5, 13, 5, 13, 1]);
            draw([1, 1, 5, 1, 5, 13]);
            draw([1.3, 1.7, 12.6, 2.2, 3.1, 9.4]);
            draw([2.5, 1.2, 11.9, 6.6, 1.2, 10.3]);
            draw([1.1, 1.1, 13.7, 3.3, 13.7, 1.1]);

            log("# Translated by the matrix");
            for each (offset in offsets) {
                draw(null, 0, 0, 0, 0, 1, offset, offset / 2);
            }

            log("# Shape translated");
            for each (offset in offsets) {
                draw(null, offset, offset / 2);
            }

            log("# Parent translated");
            for each (offset in offsets) {
                draw(null, 0.15, 0.45, offset, offset / 2);
            }

            log("# Shape, parent and matrix");
            for each (offset in offsets) {
                draw(null, 0.3, 0.15, 0.3, 0.15, 1, offset, offset);
            }

            log("# Parent scaled");
            for each (offset in offsets) {
                draw(null, offset, offset, 0.6, 0.3, 2, 0.35, 0.65);
            }
        }

        private function draw(points:Array, shapeX:Number = 0, shapeY:Number = 0, parentX:Number = 0, parentY:Number = 0, parentScale:Number = 1, matrixX:Number = 0, matrixY:Number = 0):void {
            if (points == null) {
                points = [1.25, 1.75, 12.5, 1.75, 4.25, 9.5];
            }
            var shape:Shape = new Shape();
            shape.graphics.beginFill(0xFF0000);
            shape.graphics.moveTo(points[0], points[1]);
            shape.graphics.lineTo(points[2], points[3]);
            shape.graphics.lineTo(points[4], points[5]);
            shape.graphics.endFill();
            shape.x = shapeX;
            shape.y = shapeY;

            var parent:Sprite = new Sprite();
            parent.addChild(shape);
            parent.x = parentX;
            parent.y = parentY;
            parent.scaleX = parent.scaleY = parentScale;

            var root:Sprite = new Sprite();
            root.addChild(parent);

            var bitmap:BitmapData = new BitmapData(15, 15, true, 0);
            bitmap.drawWithQuality(root, new Matrix(1, 0, 0, 1, matrixX, matrixY), null, null, null, false, "best");

            log("points " + points.join(", ") + "; shape at " + shapeX + ", " + shapeY + "; parent at " + parentX + ", " + parentY + " scaled by " + parentScale + "; matrix " + matrixX + ", " + matrixY);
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
