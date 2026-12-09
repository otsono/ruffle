package flash.filesystem {
    import __ruffle__.stub_method;

    import flash.errors.IOError;
    import flash.errors.IllegalOperationError;
    import flash.events.EventDispatcher;
    import flash.utils.ByteArray;
    import flash.utils.IDataInput;
    import flash.utils.IDataOutput;

    [API("661")]
    public class FileStream extends EventDispatcher implements IDataInput, IDataOutput {
        // The file that is open, and null when none is.
        private var _file:File = null;
        private var _mode:String = null;

        // What the open file holds.
        //
        // NOTE: A file is read whole when it is opened, and what was written
        // to it is kept when it is closed.
        private var _data:ByteArray = null;

        private var _endian:String = "bigEndian";
        private var _objectEncoding:uint = 3;
        private var _readAhead:Number = Infinity;

        public function FileStream() {
            super();
        }

        private static function notOpen():IOError {
            return new IOError("Error #2029: This URLStream object does not have a stream opened.", 2029);
        }

        // The data to read from: only a file opened for reading has any.
        private function get input():ByteArray {
            if (this._mode != FileMode.READ && this._mode != FileMode.UPDATE) {
                throw notOpen();
            }
            return this._data;
        }

        // The data to write to: a file opened to append is written at its end.
        private function get output():ByteArray {
            if (this._mode != FileMode.WRITE && this._mode != FileMode.UPDATE && this._mode != FileMode.APPEND) {
                throw notOpen();
            }
            if (this._mode == FileMode.APPEND) {
                this._data.position = this._data.length;
            }
            return this._data;
        }

        public function open(file:File, fileMode:String):void {
            if (file == null) {
                throw new TypeError("Error #2007: Parameter file must be non-null.", 2007);
            }
            if (fileMode != FileMode.READ && fileMode != FileMode.WRITE && fileMode != FileMode.UPDATE && fileMode != FileMode.APPEND) {
                throw new ArgumentError("Error #2004: One of the parameters is invalid.", 2004);
            }
            this.close();

            var data:ByteArray = fileMode == FileMode.WRITE ? null : file.readForStream();
            if (data == null) {
                if (fileMode == FileMode.READ) {
                    throw new IOError("Error #3003: File or directory does not exist.", 3003);
                }
                // Any other mode makes the file.
                data = new ByteArray();
                file.writeFromStream(data);
            }
            data.endian = this._endian;
            data.objectEncoding = this._objectEncoding;
            data.position = fileMode == FileMode.APPEND ? data.length : 0;

            this._file = file;
            this._mode = fileMode;
            this._data = data;
        }

        public function openAsync(file:File, fileMode:String):void {
            stub_method("flash.filesystem.FileStream", "openAsync");
        }

        public function close():void {
            if (this._data != null && this._mode != FileMode.READ) {
                this._file.writeFromStream(this._data);
            }
            this._file = null;
            this._mode = null;
            this._data = null;
        }

        public function truncate():void {
            if (this._mode == FileMode.APPEND) {
                // The end of the file is where it is already.
                return;
            }
            var data:ByteArray = this.output;
            data.length = data.position;
        }

        public function get position():Number {
            if (this._data == null) {
                throw notOpen();
            }
            return this._data.position;
        }

        public function set position(value:Number):void {
            if (this._data == null) {
                throw notOpen();
            }
            if (this._mode == FileMode.APPEND) {
                throw new IllegalOperationError("Error #2037: Functions called in incorrect sequence, or earlier call was unsuccessful.", 2037);
            }
            this._data.position = value;
        }

        public function get readAhead():Number {
            return this._readAhead;
        }

        public function set readAhead(value:Number):void {
            this._readAhead = value;
        }

        public function get bytesAvailable():uint {
            return this.input.bytesAvailable;
        }

        public function get endian():String {
            return this._endian;
        }

        public function set endian(value:String):void {
            // A `ByteArray` checks the value.
            var check:ByteArray = new ByteArray();
            check.endian = value;
            this._endian = value;
            if (this._data != null) {
                this._data.endian = value;
            }
        }

        public function get objectEncoding():uint {
            return this._objectEncoding;
        }

        public function set objectEncoding(value:uint):void {
            var check:ByteArray = new ByteArray();
            check.objectEncoding = value;
            this._objectEncoding = value;
            if (this._data != null) {
                this._data.objectEncoding = value;
            }
        }

        public function readBoolean():Boolean {
            return this.input.readBoolean();
        }

        public function readByte():int {
            return this.input.readByte();
        }

        public function readBytes(bytes:ByteArray, offset:uint = 0, length:uint = 0):void {
            this.input.readBytes(bytes, offset, length);
        }

        public function readDouble():Number {
            return this.input.readDouble();
        }

        public function readFloat():Number {
            return this.input.readFloat();
        }

        public function readInt():int {
            return this.input.readInt();
        }

        public function readMultiByte(length:uint, charSet:String):String {
            return this.input.readMultiByte(length, charSet);
        }

        public function readObject():* {
            return this.input.readObject();
        }

        public function readShort():int {
            return this.input.readShort();
        }

        public function readUnsignedByte():uint {
            return this.input.readUnsignedByte();
        }

        public function readUnsignedInt():uint {
            return this.input.readUnsignedInt();
        }

        public function readUnsignedShort():uint {
            return this.input.readUnsignedShort();
        }

        public function readUTF():String {
            return this.input.readUTF();
        }

        public function readUTFBytes(length:uint):String {
            return this.input.readUTFBytes(length);
        }

        public function writeBoolean(value:Boolean):void {
            this.output.writeBoolean(value);
        }

        public function writeByte(value:int):void {
            this.output.writeByte(value);
        }

        public function writeBytes(bytes:ByteArray, offset:uint = 0, length:uint = 0):void {
            this.output.writeBytes(bytes, offset, length);
        }

        public function writeDouble(value:Number):void {
            this.output.writeDouble(value);
        }

        public function writeFloat(value:Number):void {
            this.output.writeFloat(value);
        }

        public function writeInt(value:int):void {
            this.output.writeInt(value);
        }

        public function writeMultiByte(value:String, charSet:String):void {
            this.output.writeMultiByte(value, charSet);
        }

        public function writeObject(object:*):void {
            this.output.writeObject(object);
        }

        public function writeShort(value:int):void {
            this.output.writeShort(value);
        }

        public function writeUnsignedInt(value:uint):void {
            this.output.writeUnsignedInt(value);
        }

        public function writeUTF(value:String):void {
            this.output.writeUTF(value);
        }

        public function writeUTFBytes(value:String):void {
            this.output.writeUTFBytes(value);
        }
    }
}
