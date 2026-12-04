package {
    import flash.display.Sprite;
    import flash.events.Event;

    public class Test extends Sprite {
        // What was traced, for reading the result back from another movie.
        public static var output:String = "";

        private var frames:int = 0;
        private var renders:int = 0;

        public function Test() {
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
            addEventListener(Event.RENDER, onRender);
        }

        private function onEnterFrame(event:Event):void {
            frames++;
            if (frames <= 8) {
                log("frame " + frames + ": " + renders + " render events so far");
                stage.invalidate();
            }
        }

        private function onRender(event:Event):void {
            renders++;
        }

        private function log(line:String):void {
            output += line + "\n";
            trace(line);
        }
    }
}
