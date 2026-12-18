using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace Renderer.Tizen
{
    /// <summary>
    /// An ELF32 ARM shared library loaded into anonymous memory, for TVs (Tizen 4.0 to 5.5) that refuse to map a
    /// library's own file. It has to be built without thread-local storage, which only the system's loader can give.
    /// </summary>
    sealed unsafe class Elf
    {
        const int PT_LOAD = 1, PT_DYNAMIC = 2, PT_TLS = 7;
        const int DT_NULL = 0, DT_NEEDED = 1, DT_PLTRELSZ = 2, DT_HASH = 4, DT_STRTAB = 5, DT_SYMTAB = 6;
        const int DT_INIT = 12, DT_REL = 17, DT_RELSZ = 18, DT_JMPREL = 23, DT_INIT_ARRAY = 25, DT_INIT_ARRAYSZ = 27;
        const int DT_RELRSZ = 35, DT_RELR = 36, DT_GNU_HASH = 0x6ffffef5;
        const int R_ARM_ABS32 = 2, R_ARM_GLOB_DAT = 21, R_ARM_JUMP_SLOT = 22, R_ARM_RELATIVE = 23;
        const int PF_X = 1, PF_W = 2, PF_R = 4;
        const int STB_WEAK = 2;
        const int PAGE = 4096;

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void Init(int argc, IntPtr argv, IntPtr env);

        readonly Dictionary<string, IntPtr> exports = new Dictionary<string, IntPtr>();
        readonly List<string> missing = new List<string>();
        readonly Dictionary<int, uint> tags = new Dictionary<int, uint>();
        public readonly List<string> Needed = new List<string>();
        byte* bas, strtab;
        uint* symtab;

        public IntPtr Find(string name) => exports.TryGetValue(name, out IntPtr at) ? at : IntPtr.Zero;

        /// <summary>
        /// Maps libraries that may take symbols from each other, then links them, then runs their start-up code in
        /// order. `resolve` finds what none of them has, as dlsym does.
        /// </summary>
        public static List<Elf> Load(IEnumerable<byte[]> files, Func<string, IntPtr> resolve)
        {
            var all = new List<Elf>();
            var phases = new List<Action>();
            foreach (byte[] file in files)
            {
                var elf = new Elf();
                fixed (byte* bytes = file) phases.Add(elf.Map(bytes, file.Length));
                all.Add(elf);
            }
            IntPtr Find(string name)
            {
                foreach (Elf elf in all)
                {
                    IntPtr at = elf.Find(name);
                    if (at != IntPtr.Zero) return at;
                }
                return resolve(name);
            }
            foreach (Elf elf in all)
                foreach (string name in elf.Needed) Native.dlopen(name, Native.RTLD_NOW | Native.RTLD_GLOBAL);
            foreach (Elf elf in all) elf.Link(Find);
            foreach (Action protect in phases) protect();
            foreach (Elf elf in all) elf.Start();
            return all;
        }

        /// <summary>Gives what makes its memory executable, for when every library is linked.</summary>
        Action Map(byte* bytes, int length)
        {
            if (length < 52 || *(uint*)bytes != 0x464c457f || bytes[4] != 1 || *(ushort*)(bytes + 18) != 40)
                throw new BadImageFormatException("not an ARM ELF32 library");
            uint phoff = *(uint*)(bytes + 28);
            int phentsize = *(ushort*)(bytes + 42), phnum = *(ushort*)(bytes + 44);
            uint* Header(int i) => (uint*)(bytes + phoff + i * phentsize);

            uint low = uint.MaxValue, high = 0, dynamic = 0;
            for (int i = 0; i < phnum; i++)
            {
                uint* ph = Header(i);
                if (ph[0] == PT_TLS) throw new BadImageFormatException("the library has thread-local storage");
                if (ph[0] == PT_DYNAMIC) dynamic = ph[2];
                if (ph[0] != PT_LOAD) continue;
                low = Math.Min(low, ph[2] & ~(uint)(PAGE - 1));
                high = Math.Max(high, ph[2] + ph[5]);
            }
            uint span = (high - low + PAGE - 1) & ~(uint)(PAGE - 1);
            IntPtr map = Native.mmap(IntPtr.Zero, (UIntPtr)span, Native.PROT_READ | Native.PROT_WRITE,
                Native.MAP_PRIVATE | Native.MAP_ANONYMOUS, -1, IntPtr.Zero);
            if (map == Native.MAP_FAILED) throw new OutOfMemoryException("no memory for the library");
            bas = (byte*)map - low;
            for (int i = 0; i < phnum; i++)
            {
                uint* ph = Header(i);
                if (ph[0] == PT_LOAD) Buffer.MemoryCopy(bytes + ph[1], bas + ph[2], ph[5], ph[4]);
            }

            var needed = new List<uint>();
            for (uint* d = (uint*)(bas + dynamic); d[0] != DT_NULL; d += 2)
            {
                if (d[0] == DT_NEEDED) needed.Add(d[1]);
                else tags[(int)d[0]] = d[1];
            }
            strtab = bas + tags[DT_STRTAB];
            symtab = (uint*)(bas + tags[DT_SYMTAB]);
            foreach (uint name in needed) Needed.Add(Text(strtab + name));
            Export();

            var segments = new List<(uint from, uint to, uint flags)>();
            for (int i = 0; i < phnum; i++)
            {
                uint* ph = Header(i);
                if (ph[0] != PT_LOAD) continue;
                segments.Add((ph[2] & ~(uint)(PAGE - 1), (ph[2] + ph[5] + PAGE - 1) & ~(uint)(PAGE - 1), ph[6]));
            }
            return () =>
            {
                foreach (var (from, to, flags) in segments)
                {
                    int protection = ((flags & PF_R) != 0 ? Native.PROT_READ : 0) | ((flags & PF_W) != 0 ? Native.PROT_WRITE : 0)
                        | ((flags & PF_X) != 0 ? Native.PROT_EXEC : 0);
                    if ((flags & PF_X) != 0) Native.cacheflush((IntPtr)Native.ARM_cacheflush, (IntPtr)(bas + from), (IntPtr)(bas + to), 0);
                    if (Native.mprotect((IntPtr)(bas + from), (UIntPtr)(to - from), protection) != 0)
                        throw new InvalidOperationException("mprotect refused, error " + Marshal.GetLastWin32Error());
                }
            };
        }

        void Link(Func<string, IntPtr> resolve)
        {
            if (tags.TryGetValue(DT_RELR, out uint relr)) RelocateRelative(relr, tags[DT_RELRSZ]);
            if (tags.TryGetValue(DT_REL, out uint rels)) Relocate(rels, tags[DT_RELSZ], resolve);
            if (tags.TryGetValue(DT_JMPREL, out uint plt)) Relocate(plt, tags[DT_PLTRELSZ], resolve);
            if (missing.Count > 0) throw new EntryPointNotFoundException("not found: " + string.Join(" ", missing));
        }

        void Start()
        {
            if (tags.TryGetValue(DT_INIT, out uint init)) Run((IntPtr)(bas + init));
            if (tags.TryGetValue(DT_INIT_ARRAY, out uint array))
            {
                for (uint* f = (uint*)(bas + array), end = (uint*)(bas + array + tags[DT_INIT_ARRAYSZ]); f < end; f++)
                    if (*f != 0 && *f != uint.MaxValue) Run((IntPtr)(byte*)*f);
            }
        }

        static void Run(IntPtr function) => Marshal.GetDelegateForFunctionPointer<Init>(function)(0, IntPtr.Zero, IntPtr.Zero);

        void Export()
        {
            int symbols = tags.TryGetValue(DT_HASH, out uint hash)
                ? (int)((uint*)(bas + hash))[1]
                : GnuCount((uint*)(bas + tags[DT_GNU_HASH]));
            for (int i = 1; i < symbols; i++)
            {
                uint* sym = symtab + i * 4;
                int bind = ((byte*)sym)[12] >> 4;
                if (Section(sym) != 0 && (bind == 1 || bind == STB_WEAK)) exports[Text(strtab + sym[0])] = (IntPtr)(bas + sym[1]);
            }
        }

        static ushort Section(uint* sym) => *(ushort*)((byte*)sym + 14);

        IntPtr Symbol(uint index, Func<string, IntPtr> resolve)
        {
            uint* sym = symtab + index * 4;
            if (Section(sym) != 0) return (IntPtr)(bas + sym[1]);
            string name = Text(strtab + sym[0]);
            IntPtr at = resolve(name);
            if (at == IntPtr.Zero && ((byte*)sym)[12] >> 4 != STB_WEAK) missing.Add(name);
            return at;
        }

        void Relocate(uint at, uint size, Func<string, IntPtr> resolve)
        {
            for (uint* rel = (uint*)(bas + at), end = (uint*)(bas + at + size); rel < end; rel += 2)
            {
                uint* where = (uint*)(bas + rel[0]);
                uint kind = rel[1] & 0xff, index = rel[1] >> 8;
                switch (kind)
                {
                    case R_ARM_RELATIVE: *where += (uint)bas; break;
                    case R_ARM_ABS32: *where += (uint)Symbol(index, resolve); break;
                    case R_ARM_GLOB_DAT:
                    case R_ARM_JUMP_SLOT: *where = (uint)Symbol(index, resolve); break;
                    default: throw new BadImageFormatException("relocation " + kind + " is not handled");
                }
            }
        }

        /// The packed form: an address to move, then bitmaps of which of the next 31 words to move too.
        void RelocateRelative(uint at, uint size)
        {
            uint* next = null;
            for (uint* entry = (uint*)(bas + at), end = (uint*)(bas + at + size); entry < end; entry++)
            {
                if ((*entry & 1) == 0)
                {
                    next = (uint*)(bas + *entry);
                    *next++ += (uint)bas;
                    continue;
                }
                for (uint bits = *entry >> 1, i = 0; bits != 0; bits >>= 1, i++)
                    if ((bits & 1) != 0) next[i] += (uint)bas;
                next += 31;
            }
        }

        static string Text(byte* at)
        {
            int length = 0;
            while (at[length] != 0) length++;
            return System.Text.Encoding.UTF8.GetString(at, length);
        }

        /// The last chain of the highest bucket ends past the others.
        static int GnuCount(uint* table)
        {
            uint buckets = table[0], offset = table[1], words = table[2];
            uint* bucket = table + 4 + words;
            uint* chain = bucket + buckets;
            uint last = 0;
            for (uint i = 0; i < buckets; i++) last = Math.Max(last, bucket[i]);
            if (last < offset) return (int)offset;
            while ((chain[last - offset] & 1) == 0) last++;
            return (int)last + 1;
        }
    }
}
