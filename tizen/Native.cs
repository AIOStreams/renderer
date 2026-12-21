using System;
using System.Runtime.InteropServices;
using System.Text;

namespace Renderer.Tizen
{
    static class Native
    {
        [DllImport("libdl.so.2")] public static extern IntPtr dlopen(string path, int flags);
        [DllImport("libdl.so.2")] public static extern IntPtr dlsym(IntPtr handle, string name);
        [DllImport("libdl.so.2")] static extern IntPtr dlerror();
        [DllImport("libc.so.6", SetLastError = true)] public static extern IntPtr mmap(IntPtr at, UIntPtr size, int protection, int flags, int fd, IntPtr offset);
        [DllImport("libc.so.6", SetLastError = true)] public static extern int mprotect(IntPtr at, UIntPtr size, int protection);
        [DllImport("libc.so.6", EntryPoint = "syscall")] public static extern IntPtr cacheflush(IntPtr number, IntPtr start, IntPtr end, int flags);

        public const int RTLD_NOW = 2, RTLD_GLOBAL = 0x100;
        public const int PROT_READ = 1, PROT_WRITE = 2, PROT_EXEC = 4;
        public const int MAP_PRIVATE = 2, MAP_ANONYMOUS = 0x20;
        public const int ARM_cacheflush = 0x0f0002;
        public static readonly IntPtr MAP_FAILED = new IntPtr(-1);

        // The first call binds dlerror, which clears the error it would have read.
        static Native() => dlerror();

        public static string Error() => Text(dlerror()) ?? "unknown";

        // Marshal.PtrToStringAnsi can throw on Tizen 4.
        public static string Text(IntPtr at)
        {
            if (at == IntPtr.Zero) return null;
            int length = 0;
            while (Marshal.ReadByte(at, length) != 0) length++;
            var bytes = new byte[length];
            Marshal.Copy(at, bytes, 0, length);
            return Encoding.UTF8.GetString(bytes);
        }
    }
}
