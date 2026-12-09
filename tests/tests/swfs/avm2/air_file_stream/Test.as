package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
    }
}

import flash.filesystem.File;
import flash.filesystem.FileMode;
import flash.filesystem.FileStream;
import flash.utils.ByteArray;

// Every line is what AIR 29 prints. Only files of the application storage
// directory are looked at.
function attempt(what:String, f:Function):void
{
    try { trace(what + ": " + f()); }
    catch (e:Error) { trace(what + ": threw " + Object(e).constructor + " #" + e.errorID); }
}

function removeLeftovers():void
{
    for each (var name:String in ["ruffle_probe.dat", "ruffle_probe2.dat", "ruffle_probe3.dat"])
    {
        var file:File = File.applicationStorageDirectory.resolvePath(name);
        if (file.exists) { file.deleteFile(); }
    }
}
removeLeftovers();

trace("modes: " + [FileMode.READ, FileMode.WRITE, FileMode.APPEND, FileMode.UPDATE].join(","));
trace("separator: " + File.separator);
var root:File = File.applicationStorageDirectory;
trace("root url: " + root.url + ", exists: " + root.exists + ", isDirectory: " + root.isDirectory + "");
var f:File = root.resolvePath("ruffle_probe.dat");
trace("file url: " + f.url + ", name: " + f.name + ", extension: " + f.extension + ", exists: " + f.exists + ", isDirectory: " + f.isDirectory);
attempt("size of a missing file", function():* { return f.size; });
attempt("parent url", function():* { return f.parent.url; });

var fs:FileStream = new FileStream();
attempt("bytesAvailable before open", function():* { return fs.bytesAvailable; });
attempt("position before open", function():* { return fs.position; });
attempt("read before open", function():* { return fs.readByte(); });
attempt("write before open", function():* { fs.writeByte(1); return "ok"; });
attempt("close before open", function():* { fs.close(); return "ok"; });
attempt("open missing for READ", function():* { fs.open(f, FileMode.READ); return "ok"; });
attempt("open with a bad mode", function():* { fs.open(f, "nonsense"); return "ok"; });
attempt("open null", function():* { fs.open(null, FileMode.READ); return "ok"; });

attempt("open WRITE", function():* { fs.open(f, FileMode.WRITE); return "ok, exists now: " + f.exists + ", position " + fs.position + ", bytesAvailable " + fs.bytesAvailable; });
attempt("write", function():* { fs.writeUTFBytes("hello"); fs.writeShort(0x0102); return "position " + fs.position + ", bytesAvailable " + fs.bytesAvailable + ", size on disk " + f.size; });
attempt("read while open for WRITE", function():* { return fs.readByte(); });
attempt("endian, objectEncoding", function():* { return fs.endian + ", " + fs.objectEncoding; });
attempt("close", function():* { fs.close(); return "ok, size " + f.size + ", exists " + f.exists; });
attempt("close twice", function():* { fs.close(); return "ok"; });
attempt("write after close", function():* { fs.writeByte(1); return "ok"; });

attempt("open READ", function():* { fs.open(f, FileMode.READ); return "position " + fs.position + ", bytesAvailable " + fs.bytesAvailable; });
attempt("read", function():* { var s:String = fs.readUTFBytes(5); return s + " " + fs.readShort() + ", position " + fs.position + ", bytesAvailable " + fs.bytesAvailable; });
attempt("read past the end", function():* { return fs.readByte(); });
attempt("write while open for READ", function():* { fs.writeByte(1); return "ok"; });
attempt("seek and readBytes", function():* { fs.position = 1; var b:ByteArray = new ByteArray(); fs.readBytes(b); return b.length + " bytes, first " + b[0] + ", position " + fs.position; });
attempt("position past the end", function():* { fs.position = 100; return fs.position + ", bytesAvailable " + fs.bytesAvailable; });
attempt("open again without close", function():* { fs.open(f, FileMode.READ); return "position " + fs.position; });
fs.close();

attempt("APPEND", function():* { fs.open(f, FileMode.APPEND); var p = fs.position; fs.writeByte(9); fs.position = 0; fs.writeByte(8); var q = fs.position; fs.close(); return "position at open " + p + ", after " + q + ", size " + f.size; });
attempt("UPDATE", function():* { fs.open(f, FileMode.UPDATE); var p = fs.position; var a = fs.bytesAvailable; fs.writeByte(72); fs.position = 0; var c = fs.readUTFBytes(5); fs.close(); return "position at open " + p + ", available " + a + ", reads " + c + ", size " + f.size; });
attempt("WRITE truncates", function():* { fs.open(f, FileMode.WRITE); var s = f.size; fs.writeByte(1); fs.close(); return "size at open " + s + ", after " + f.size; });
attempt("truncate", function():* { fs.open(f, FileMode.UPDATE); fs.writeUTFBytes("abcdef"); fs.position = 2; fs.truncate(); fs.close(); return "size " + f.size; });
attempt("UPDATE on a missing file", function():* { var g = root.resolvePath("ruffle_probe2.dat"); fs.open(g, FileMode.UPDATE); fs.close(); var r:String = "exists " + g.exists + ", size " + g.size; g.deleteFile(); return r; });
attempt("APPEND on a missing file", function():* { var g = root.resolvePath("ruffle_probe3.dat"); fs.open(g, FileMode.APPEND); fs.close(); var r:String = "exists " + g.exists; g.deleteFile(); return r; });

var d = root.resolvePath("ruffle_probe_dir");
attempt("dir before", function():* { return "exists " + d.exists + ", isDirectory " + d.isDirectory; });
attempt("write into a missing dir", function():* { var g = d.resolvePath("in/side.txt"); fs.open(g, FileMode.WRITE); fs.writeByte(1); fs.close(); return "url " + g.url + ", exists " + g.exists + ", dir exists " + d.exists + ", isDirectory " + d.isDirectory; });
attempt("open a directory for READ", function():* { fs.open(d, FileMode.READ); return "ok"; });
attempt("deleteFile on a directory", function():* { d.deleteFile(); return "ok"; });
attempt("deleteDirectory true", function():* { d.deleteDirectory(true); return "ok, exists " + d.exists; });
attempt("createDirectory", function():* { d.createDirectory(); var r:String = "exists " + d.exists + ", isDirectory " + d.isDirectory; d.createDirectory(); d.deleteDirectory(); return r + ", after delete " + d.exists; });
attempt("deleteFile", function():* { f.deleteFile(); return "exists " + f.exists; });
attempt("deleteFile when missing", function():* { f.deleteFile(); return "ok"; });
attempt("resolvePath with ..", function():* { return root.resolvePath("a/../b.txt").url; });
attempt("resolvePath above the root", function():* { return root.resolvePath("../x.txt").url; });
attempt("new File(app-storage url)", function():* { return new File("app-storage:/q.txt").url; });
attempt("same object twice", function():* { return File.applicationStorageDirectory === File.applicationStorageDirectory; });

attempt("WRITE: position at open", function():* { fs.open(f, FileMode.WRITE); return fs.position; });
attempt("WRITE: after 5 bytes, position", function():* { fs.writeUTFBytes("hello"); return fs.position; });
attempt("WRITE: size on disk while open", function():* { return f.size; });
attempt("WRITE: seek back and write", function():* { fs.position = 1; fs.writeByte(69); return fs.position; });
attempt("WRITE: seek past the end and write", function():* { fs.position = 8; fs.writeByte(1); return fs.position; });
attempt("WRITE: bytesAvailable", function():* { return fs.bytesAvailable; });
fs.close();
attempt("size after", function():* { return f.size; });
attempt("content", function():* { fs.open(f, FileMode.READ); var b:ByteArray = new ByteArray(); fs.readBytes(b); fs.close(); var a:Array = []; for (var i:int = 0; i < b.length; i++) { a.push(b[i]); } return a.join(" "); });
attempt("APPEND: position at open", function():* { fs.open(f, FileMode.APPEND); return fs.position; });
attempt("APPEND: write, position", function():* { fs.writeByte(9); return fs.position; });
attempt("APPEND: set position", function():* { fs.position = 0; return fs.position; });
attempt("APPEND: write again, position", function():* { fs.writeByte(8); return fs.position; });
attempt("APPEND: bytesAvailable", function():* { return fs.bytesAvailable; });
attempt("APPEND: read", function():* { return fs.readByte(); });
attempt("APPEND: truncate", function():* { fs.truncate(); return "ok"; });
fs.close();
attempt("size after append", function():* { return f.size; });
attempt("UPDATE: read then write at the end", function():* { fs.open(f, FileMode.UPDATE); fs.position = fs.bytesAvailable; fs.writeByte(7); var p = fs.position; fs.position = 0; var a = fs.bytesAvailable; fs.close(); return "position " + p + ", available from 0: " + a; });
attempt("READ: truncate", function():* { fs.open(f, FileMode.READ); fs.truncate(); return "ok"; });
fs.close();
attempt("readBytes with a length past the end", function():* { fs.open(f, FileMode.READ); var b:ByteArray = new ByteArray(); fs.readBytes(b, 0, 100); return b.length; });
fs.close();
attempt("endian set before open is kept", function():* { fs.endian = "littleEndian"; fs.open(f, FileMode.WRITE); fs.writeShort(1); fs.close(); fs.open(f, FileMode.READ); var v = fs.readByte(); fs.close(); return v + ", endian " + fs.endian; });
attempt("type and extension", function():* { return f.type + ", " + f.extension + ", no dot: " + root.resolvePath("plain").extension + "/" + root.resolvePath("plain").type; });
attempt("root parent is a File", function():* { return root.parent != null; });
attempt("resolvePath of a url", function():* { return root.resolvePath("app-storage:/z.txt").url; });
attempt("resolvePath empty", function():* { return root.resolvePath("").url; });
attempt("resolvePath trailing slash", function():* { return root.resolvePath("a/b/").url; });
attempt("resolvePath backslash", function():* { return root.resolvePath("a\\b.txt").url; });
attempt("resolvePath space", function():* { return root.resolvePath("a b.txt").url + " | " + root.resolvePath("a b.txt").name; });
attempt("createDirectory nested", function():* { var d = root.resolvePath("ruffle_pd/x/y"); d.createDirectory(); var r:String = "parent exists " + d.parent.exists + ", " + d.parent.isDirectory; root.resolvePath("ruffle_pd").deleteDirectory(true); return r; });
attempt("deleteDirectory on a missing dir", function():* { root.resolvePath("ruffle_nope").deleteDirectory(); return "ok"; });
attempt("deleteDirectory on a file", function():* { f.deleteDirectory(); return "ok, exists " + f.exists; });
attempt("createDirectory on a file", function():* { fs.open(f, FileMode.WRITE); fs.close(); f.createDirectory(); return "ok, isDirectory " + f.isDirectory; });
attempt("size of a directory", function():* { var d = root.resolvePath("ruffle_pd2"); d.createDirectory(); var r = d.size; d.deleteDirectory(); return r; });
attempt("open WRITE on a directory", function():* { var d = root.resolvePath("ruffle_pd3"); d.createDirectory(); try { fs.open(d, FileMode.WRITE); } finally { d.deleteDirectory(); } return "ok"; });
removeLeftovers();
