using System.Formats.Tar;
using System.IO.Compression;
using ICSharpCode.SharpZipLib.BZip2;

namespace TooVoice;

/// <summary>
/// Extract a downloaded model archive. .NET's tar reader refuses entries that would land outside the target folder
/// (and links), so a broken or hostile archive cannot write elsewhere.
/// </summary>
internal static class Archive
{
    public static void Extract(string archive, string into)
    {
        Directory.CreateDirectory(into);
        string name = archive.ToLowerInvariant();
        try
        {
            if (name.EndsWith(".zip")) { ZipFile.ExtractToDirectory(archive, into, overwriteFiles: true); return; }
            using var file = File.OpenRead(archive);
            using Stream data = name.EndsWith(".bz2") ? new BZip2InputStream(file) { IsStreamOwner = false }
                : name.EndsWith(".gz") || name.EndsWith(".tgz") ? new GZipStream(file, CompressionMode.Decompress, leaveOpen: true)
                : file;
            TarFile.ExtractToDirectory(data, into, overwriteFiles: true);
        }
        catch (Exception ex) { throw new InvalidDataException("解压失败，压缩包可能没下载完整，请重新下载", ex); }
    }
}
