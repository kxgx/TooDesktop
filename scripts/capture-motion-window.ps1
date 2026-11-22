param([long]$WindowHandle, [string]$OutputPath)
$ErrorActionPreference = 'Stop'
Add-Type -ReferencedAssemblies System.Drawing @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public static class MotionCapture {
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rect rect);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    public static void Save(long handle, string path) {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        Rect r; IntPtr window=new IntPtr(handle);
        if(!IsWindowVisible(window)||!GetWindowRect(window,out r)) throw new Exception("Motion window unavailable");
        using(Bitmap bitmap=new Bitmap(r.Right-r.Left,r.Bottom-r.Top)) {
            using(Graphics graphics=Graphics.FromImage(bitmap)) graphics.CopyFromScreen(r.Left,r.Top,0,0,bitmap.Size);
            bitmap.Save(path,ImageFormat.Png);
        }
    }
}
'@
[MotionCapture]::Save($WindowHandle, $OutputPath)
