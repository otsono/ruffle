package {
    import flash.display.GraphicsPath;
    import flash.display.GraphicsSolidFill;
    import flash.display.GraphicsStroke;
    import flash.display.IGraphicsData;
    import flash.display.Shape;
    import flash.display.Sprite;

    public class Test extends Sprite {
        // What was traced, for reading the result back from another movie.
        public static var output:String = "";

        public function Test() {
            // The height of a horizontal line shows how thick its stroke is.
            for each (var thickness:Number in [0, 0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3.5, 4.5, 4.51, 10.2, 254.5, 255, 300, -1]) {
                var shape:Shape = new Shape();
                shape.graphics.lineStyle(thickness);
                shape.graphics.moveTo(10, 10);
                shape.graphics.lineTo(50, 10);
                log("thickness " + thickness + ": height " + shape.height);

                shape = new Shape();
                var stroke:GraphicsStroke = new GraphicsStroke(thickness);
                stroke.fill = new GraphicsSolidFill(0);
                var path:GraphicsPath = new GraphicsPath();
                path.moveTo(10, 10);
                path.lineTo(50, 10);
                shape.graphics.drawGraphicsData(new <IGraphicsData>[stroke, path]);
                log("GraphicsStroke with thickness " + thickness + ": height " + shape.height);
            }
        }

        private function log(line:String):void {
            output += line + "\n";
            trace(line);
        }
    }
}
