package {
    import flash.display.Sprite;
    import flash.utils.ByteArray;

    // What ByteArray.readObject throws for data it can't read, and where it leaves the position.
    public class Test extends Sprite {
        public function Test() {
            for each (var encoding:int in [3, 0]) {
                trace("objectEncoding " + encoding);
                read(encoding, "empty", []);
                read(encoding, "unknown marker", [0x20]);
                read(encoding, "cut short number", encoding == 3 ? [0x05, 0x01, 0x02] : [0x00, 0x01, 0x02]);
                read(encoding, "cut short string", encoding == 3 ? [0x06, 0x0b, 0x61] : [0x02, 0x00, 0x05, 0x61]);
                read(encoding, "cut short array", encoding == 3 ? [0x09, 0x05, 0x01, 0x04] : [0x0a, 0, 0, 0, 2, 0x05]);
                read(encoding, "bad reference", encoding == 3 ? [0x06, 0x04] : [0x07, 0x00, 0x05]);
                read(encoding, "valid then junk", encoding == 3 ? [0x04, 0x05, 0x20] : [0x05, 0x20]);
            }
            trace("frame 8");
        }

        private static function read(encoding:int, name:String, bytes:Array):void {
            var b:ByteArray = new ByteArray();
            b.objectEncoding = encoding;
            for each (var x:int in bytes) b.writeByte(x);
            b.position = 0;
            try {
                var v:* = b.readObject();
                trace("  " + name + ": " + v + " (position " + b.position + ")");
            } catch (e:Error) {
                trace("  " + name + ": " + Object(e).constructor + " #" + e.errorID + " " + e.message + " (position " + b.position + ")");
            }
        }
    }
}
