package flash.filesystem {
    import __ruffle__.stub_constructor;
    import __ruffle__.stub_getter;
    import __ruffle__.stub_method;

    import flash.errors.IOError;
    import flash.net.FileReference;
    import flash.utils.ByteArray;

    [API("661")]
    public class File extends FileReference {
        private static const STORAGE_URL:String = "app-storage:/";

        // The name under which a directory of the application storage
        // directory is kept.
        private static const DIRECTORY_ENTRY:String = ".directory";

        private static var _applicationDirectory:File = null;
        private static var _documentsDirectory:File = null;
        private static var _userDirectory:File = null;

        // The path of the file below the application storage directory, with
        // `/` between its parts and none at either end, or null for a file
        // that is anywhere else.
        //
        // NOTE: Only the application storage directory is implemented. Its
        // files are kept by the storage backend, like shared objects are, so
        // they are not files that other programs find where AIR puts them.
        private var _storagePath:String = null;

        public function File(path:String = null) {
            if (path != null && path.indexOf(STORAGE_URL) == 0) {
                var parts:Array = path.substr(STORAGE_URL.length).split("/");
                for (var i:int = 0; i < parts.length; i++) {
                    parts[i] = decodeURIComponent(parts[i]);
                }
                this._storagePath = resolve([], parts);
            } else {
                stub_constructor("flash.filesystem.File");
            }
        }

        private static native function sizeInStorage(path:String):Number;
        private static native function readStorage(path:String):ByteArray;
        private static native function writeStorage(path:String, data:ByteArray):Boolean;
        private static native function removeFromStorage(path:String):void;

        // Follows `parts` from the directory `base`.
        //
        // NOTE: A path that leaves the application storage directory is that
        // directory itself in AIR, whatever comes after.
        private static function resolve(base:Array, parts:Array):String {
            var result:Array = base.concat();
            for each (var part:String in parts) {
                if (part == "..") {
                    if (result.length == 0) {
                        return "";
                    }
                    result.pop();
                } else if (part != "" && part != ".") {
                    result.push(part);
                }
            }
            return result.join("/");
        }

        private static function inStorage(storagePath:String):File {
            var file:File = new File(STORAGE_URL);
            file._storagePath = storagePath;
            return file;
        }

        private static function error(id:int):IOError {
            var message:String = "File I/O Error.";
            if (id == 3003) {
                message = "File or directory does not exist.";
            } else if (id == 3006) {
                message = "Not a file.";
            } else if (id == 3007) {
                message = "Not a directory.";
            }
            return new IOError("Error #" + id + ": " + message, id);
        }

        public static function get applicationDirectory():File {
            stub_getter("flash.filesystem.File", "applicationDirectory");

            if (_applicationDirectory === null) {
                _applicationDirectory = new File();
            }

            return _applicationDirectory;
        }

        public static function get applicationStorageDirectory():File {
            return inStorage("");
        }

        public static function get documentsDirectory():File {
            stub_getter("flash.filesystem.File", "documentsDirectory");

            if (_documentsDirectory === null) {
                _documentsDirectory = new File();
            }

            return _documentsDirectory;
        }

        public static function get userDirectory():File {
            stub_getter("flash.filesystem.File", "userDirectory");

            if (_userDirectory === null) {
                _userDirectory = new File();
            }

            return _userDirectory;
        }

        public static function get separator():String {
            stub_getter("flash.filesystem.File", "separator");

            return "/";
        }

        private function get parts():Array {
            return this._storagePath == "" ? [] : this._storagePath.split("/");
        }

        public function resolvePath(path:String):File {
            if (this._storagePath !== null && path.charAt(0) != "/") {
                return inStorage(resolve(this.parts, path.split("/")));
            }

            stub_method("flash.filesystem.File", "resolvePath");

            return new File();
        }

        public function get exists():Boolean {
            if (this._storagePath !== null) {
                return this.isDirectory || sizeInStorage(this._storagePath) >= 0;
            }

            stub_getter("flash.filesystem.File", "exists");

            return false;
        }

        public function get isDirectory():Boolean {
            if (this._storagePath !== null) {
                return this._storagePath == "" || sizeInStorage(this._storagePath + "/" + DIRECTORY_ENTRY) >= 0;
            }

            stub_getter("flash.filesystem.File", "isDirectory");

            return false;
        }

        public function get parent():File {
            if (this._storagePath !== null) {
                // NOTE: In AIR, too, the application storage directory has no parent.
                return this._storagePath == "" ? null : inStorage(resolve(this.parts, [".."]));
            }

            stub_getter("flash.filesystem.File", "parent");

            return null;
        }

        override public function get name():String {
            if (this._storagePath !== null) {
                var parts:Array = this.parts;
                return parts.length == 0 ? "" : parts[parts.length - 1];
            }

            return super.name;
        }

        override public function get size():Number {
            if (this._storagePath !== null) {
                if (this.isDirectory) {
                    return 0;
                }
                var size:Number = sizeInStorage(this._storagePath);
                if (size < 0) {
                    throw error(3003);
                }
                return size;
            }

            return super.size;
        }

        override public function get type():String {
            if (this._storagePath !== null) {
                // NOTE: A File has no type in AIR, whatever its name.
                return null;
            }

            return super.type;
        }

        [API("661")]
        override public function get extension():String {
            if (this._storagePath !== null) {
                var name:String = this.name;
                var dot:int = name.lastIndexOf(".");
                return dot < 0 ? null : name.substr(dot + 1);
            }

            return super.extension;
        }

        public function get nativePath():String {
            stub_getter("flash.filesystem.File", "nativePath");

            return "";
        }

        public function get url():String {
            if (this._storagePath !== null) {
                var parts:Array = this.parts;
                for (var i:int = 0; i < parts.length; i++) {
                    parts[i] = encodeURIComponent(parts[i]);
                }
                return STORAGE_URL + parts.join("/");
            }

            stub_getter("flash.filesystem.File", "url");

            return "";
        }

        public function canonicalize():void {
            stub_method("flash.filesystem.File", "canonicalize");
        }

        // Makes this directory and the ones it is in.
        private function makeDirectories():void {
            var parts:Array = this.parts;
            var empty:ByteArray = new ByteArray();
            for (var i:int = 1; i <= parts.length; i++) {
                var entry:String = parts.slice(0, i).join("/") + "/" + DIRECTORY_ENTRY;
                if (sizeInStorage(entry) < 0) {
                    writeStorage(entry, empty);
                }
            }
        }

        public function createDirectory():void {
            if (this._storagePath !== null) {
                if (this.exists && !this.isDirectory) {
                    throw error(3007);
                }
                this.makeDirectories();
                return;
            }

            stub_method("flash.filesystem.File", "createDirectory");
        }

        public function deleteDirectory(deleteDirectoryContents:Boolean = false):void {
            if (this._storagePath !== null) {
                if (!this.exists) {
                    throw error(3003);
                }
                if (!this.isDirectory) {
                    throw error(3007);
                }
                // The storage backend cannot say what a directory holds.
                stub_method("flash.filesystem.File", "deleteDirectory", "with the contents of the directory");
                if (this._storagePath != "") {
                    removeFromStorage(this._storagePath + "/" + DIRECTORY_ENTRY);
                }
                return;
            }

            stub_method("flash.filesystem.File", "deleteDirectory");
        }

        public function deleteFile():void {
            if (this._storagePath !== null) {
                if (this.isDirectory) {
                    throw error(3006);
                }
                if (!this.exists) {
                    throw error(3003);
                }
                removeFromStorage(this._storagePath);
                return;
            }

            stub_method("flash.filesystem.File", "deleteFile");
        }

        public function getDirectoryListing():Array {
            stub_method("flash.filesystem.File", "getDirectoryListing");

            return [];
        }

        public function moveTo(newLocation:FileReference, overwrite:Boolean = false):void {
            stub_method("flash.filesystem.File", "moveTo");
        }

        // What the file holds, for a `FileStream`: null when there is no such
        // file. A file that is not in the application storage directory does
        // not exist.
        internal function readForStream():ByteArray {
            if (this._storagePath === null) {
                stub_method("flash.filesystem.FileStream", "open", "outside the application storage directory");
                return null;
            }
            if (this.isDirectory) {
                throw error(3006);
            }
            return readStorage(this._storagePath);
        }

        // Keeps what a `FileStream` wrote, making the directories the file is in.
        internal function writeFromStream(data:ByteArray):void {
            if (this._storagePath === null) {
                stub_method("flash.filesystem.FileStream", "open", "outside the application storage directory");
                return;
            }
            if (this.isDirectory) {
                throw error(3006);
            }
            if (this.parent != null) {
                this.parent.makeDirectories();
            }
            writeStorage(this._storagePath, data);
        }
    }
}
