using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace Renderer.Tizen
{
    /// <summary>What the page needs from the app. Paths are folders on the TV.</summary>
    public sealed class Page
    {
        /// <summary>The page's files, from which `Address` takes its own.</summary>
        public string Folder;
        public string Address;
        /// <summary>Runs before any script of the page's own.</summary>
        public string StartScript = "";
        /// <summary>The global through which the page and the app send each other messages.</summary>
        public string Port = "";
        public string UserAgent = "";
        public string Language = "en";
        public string Cache;
        public string Data;
        public string Log;
    }

    /// <summary>
    /// A page drawn by our renderer in a window of its own over the whole screen, with the remote's keys. Made and
    /// ended on the thread that runs Ecore's main loop; its events come from other threads.
    /// </summary>
    public sealed class Renderer : IDisposable
    {
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void Tell(int kind, IntPtr text, IntPtr extra, int flag);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate IntPtr StartPage(ref Start start, Tell tell);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void Send(IntPtr running, byte[] text);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void Stop(IntPtr running);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void Toggle(IntPtr running, int on);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate float Measure(IntPtr running);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void CutPage(IntPtr running, float left, float top, float width, float height, float topRadius, float bottomRadius);

        [StructLayout(LayoutKind.Sequential)]
        struct Start
        {
            public IntPtr Folder, Address, StartScript, Port, UserAgent, Language, Cache, Data, Log;
        }

        /// <summary>By the names each Tizen gives them. Ours takes its symbols from them.</summary>
        static readonly string[][] System =
        {
            new[] { "libEGL.so.1", "libEGL.so" },
            new[] { "libGLESv2.so.2", "libGLESv2.so" },
            new[] { "libwayland-egl.so.1", "libwayland-egl.so" },
            new[] { "libecore.so.1", "libecore.so" },
            new[] { "libecore_input.so.1", "libecore_input.so" },
            new[] { "libecore_wl2.so.1", "libecore_wl2.so" },
            new[] { "libdlog.so.0", "libdlog.so" },
        };

        public event Action<string> Message, Link, Failed;
        /// <summary>The focused field's text and kind, and whether it asks for the keyboard; null text for none.</summary>
        public event Action<string, string, bool> Field;
        /// <summary>"dlopen", or "own loader" on TVs that refuse our library's file.</summary>
        public readonly string LoadedBy;
        /// <summary>The window's pixels to a CSS pixel.</summary>
        public readonly float Scale;

        readonly Tell tell;
        readonly Send post, type;
        readonly Stop stop, focus;
        readonly Toggle seeThrough;
        readonly CutPage cut;
        IntPtr running;

        Renderer(string libraries, Page page, Action<string> doing)
        {
            doing("loading the TV's libraries");
            foreach (string[] names in System)
            {
                bool loaded = false;
                foreach (string name in names) loaded = loaded || Native.dlopen(name, Native.RTLD_NOW | Native.RTLD_GLOBAL) != IntPtr.Zero;
                if (!loaded) throw new DllNotFoundException(string.Join(" or ", names) + ": " + Native.Error());
            }
            Func<string, IntPtr> find = Load(libraries, doing, out LoadedBy);
            T Function<T>(string name) where T : class
            {
                IntPtr at = find(name);
                if (at == IntPtr.Zero) throw new EntryPointNotFoundException(name);
                return Marshal.GetDelegateForFunctionPointer(at, typeof(T)) as T;
            }
            var start = Function<StartPage>("renderer_start");
            post = Function<Send>("renderer_post");
            type = Function<Send>("renderer_type");
            stop = Function<Stop>("renderer_stop");
            focus = Function<Stop>("renderer_focus");
            seeThrough = Function<Toggle>("renderer_see_through");
            cut = Function<CutPage>("renderer_cut");
            var scale = Function<Measure>("renderer_scale");

            tell = OnTell;
            var texts = new List<IntPtr>();
            IntPtr Text(string value)
            {
                byte[] bytes = Bytes(value ?? "");
                IntPtr at = Marshal.AllocHGlobal(bytes.Length);
                Marshal.Copy(bytes, 0, at, bytes.Length);
                texts.Add(at);
                return at;
            }
            try
            {
                var args = new Start
                {
                    Folder = Text(page.Folder),
                    Address = Text(page.Address),
                    StartScript = Text(page.StartScript),
                    Port = Text(page.Port),
                    UserAgent = Text(page.UserAgent),
                    Language = Text(page.Language),
                    Cache = Text(page.Cache),
                    Data = Text(page.Data),
                    Log = Text(page.Log),
                };
                doing("starting the page");
                running = start(ref args, tell);
            }
            finally
            {
                foreach (IntPtr at in texts) Marshal.FreeHGlobal(at);
            }
            if (running == IntPtr.Zero) throw new InvalidOperationException("the page did not start");
            Scale = scale(running);
        }

        /// <summary>`libraries` holds libscript.so and librenderer.so. `doing` hears each step, as a crash ends the process without a word.</summary>
        public static Renderer Open(string libraries, Page page, Action<string> doing = null) => new Renderer(libraries, page, doing ?? (_ => { }));

        static Func<string, IntPtr> Load(string libraries, Action<string> doing, out string loadedBy)
        {
            doing("loading ours");
            string script = Path.Combine(libraries, "libscript.so"), renderer = Path.Combine(libraries, "librenderer.so");
            if (Native.dlopen(script, Native.RTLD_NOW | Native.RTLD_GLOBAL) != IntPtr.Zero)
            {
                IntPtr handle = Native.dlopen(renderer, Native.RTLD_NOW);
                if (handle != IntPtr.Zero)
                {
                    loadedBy = "dlopen";
                    return name => Native.dlsym(handle, name);
                }
            }
            doing("loading ours itself, as the TV refused: " + Native.Error());
            var files = new[] { File.ReadAllBytes(script), File.ReadAllBytes(renderer) };
            Elf ours = Elf.Load(files, name => Native.dlsym(IntPtr.Zero, name))[1];
            loadedBy = "own loader";
            return ours.Find;
        }

        static byte[] Bytes(string text)
        {
            byte[] bytes = Encoding.UTF8.GetBytes(text + "\0");
            return bytes;
        }

        static string Text(IntPtr at)
        {
            if (at == IntPtr.Zero) return null;
            int length = 0;
            while (Marshal.ReadByte(at, length) != 0) length++;
            var bytes = new byte[length];
            Marshal.Copy(at, bytes, 0, length);
            return Encoding.UTF8.GetString(bytes);
        }

        void OnTell(int kind, IntPtr text, IntPtr extra, int flag)
        {
            switch (kind)
            {
                case 0: Message?.Invoke(Text(text)); break;
                case 1: Link?.Invoke(Text(text)); break;
                case 2: Failed?.Invoke(Text(text)); break;
                case 3: Field?.Invoke(Text(text), Text(extra), flag != 0); break;
                case 4: Field?.Invoke(null, null, false); break;
            }
        }

        /// <summary>To the page's port.</summary>
        public void Post(string message) => post(running, Bytes(message));

        /// <summary>Replaces the focused field's text, as typing would.</summary>
        public void Type(string text) => type(running, Bytes(text));

        /// <summary>Gives the keys back to the page after a window of ours had them.</summary>
        public void Focus() => focus(running);

        /// <summary>Whether what the page leaves unpainted shows the app's windows beneath.</summary>
        public void SeeThrough(bool on) => seeThrough(running, on ? 1 : 0);

        /// <summary>Leaves part of the page clear, in the window's pixels, or with a width of 0 fills it in again.</summary>
        public void Cut(float left, float top, float width, float height, float topRadius, float bottomRadius) =>
            cut(running, left, top, width, height, topRadius, bottomRadius);

        public void Dispose()
        {
            if (running == IntPtr.Zero) return;
            stop(running);
            running = IntPtr.Zero;
        }
    }
}
