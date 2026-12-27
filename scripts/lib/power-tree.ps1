# Shared EcoQoS (efficiency mode) read-back helper for the live proofs.
#
# Reads the 12-byte power-throttling state of a process through the kernel
# (NtQueryInformationProcess class 77; the documented GetProcessInformation
# returns error 87 on Windows 11 22621), CPU time through GetProcessTimes, and
# the flags of every living descendant so proofs can check Alice and all of its
# WebView2 child processes. Dot-source it from a proof script:
#
#   . (Join-Path $PSScriptRoot "lib\power-tree.ps1")
#   [PowerTree]::Flags($app.Id)
#   [PowerTree]::TreeFlags($app.Id)
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class PowerTree {
    [StructLayout(LayoutKind.Sequential)] struct State { public uint Version, Control, Flags; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Entry { public uint Size, Usage, Pid; public UIntPtr Heap; public uint Module, Threads, Parent; public int PriClass; public uint Flags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string Exe; }
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("ntdll.dll")] static extern int NtQueryInformationProcess(IntPtr process, int cls, out State info, int size, out int len);
    [DllImport("kernel32.dll")] static extern bool GetProcessTimes(IntPtr process, out long creation, out long exit, out long kernel, out long user);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")] static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32First(IntPtr snap, ref Entry entry);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32Next(IntPtr snap, ref Entry entry);
    public static int Flags(int pid) {
        IntPtr h = OpenProcess(0x0400, false, pid);
        if (h == IntPtr.Zero) return -1;
        try {
            State s; int len;
            int status = NtQueryInformationProcess(h, 77, out s, Marshal.SizeOf(typeof(State)), out len);
            return status == 0 ? (int)s.Flags : -1;
        } finally { CloseHandle(h); }
    }
    public static double CpuMs(int pid) {
        IntPtr h = OpenProcess(0x1000, false, pid);
        if (h == IntPtr.Zero) return -1;
        try {
            long c, e, k, u;
            if (!GetProcessTimes(h, out c, out e, out k, out u)) return -1;
            return (k + u) / 10000.0;
        } finally { CloseHandle(h); }
    }
    // Flags of every living descendant of root (Alice's WebView2 child processes).
    public static int[] TreeFlags(int root) {
        var pairs = new System.Collections.Generic.List<uint[]>();
        IntPtr snap = CreateToolhelp32Snapshot(2, 0);
        if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return new int[0];
        try {
            Entry e = new Entry(); e.Size = (uint)Marshal.SizeOf(typeof(Entry));
            if (Process32First(snap, ref e)) {
                do { if (e.Pid != (uint)root) pairs.Add(new uint[] { e.Pid, e.Parent }); } while (Process32Next(snap, ref e));
            }
        } finally { CloseHandle(snap); }
        var tree = new System.Collections.Generic.List<uint>(); tree.Add((uint)root);
        for (int i = 0; i < tree.Count; i++) {
            foreach (uint[] p in pairs) { if (p[1] == tree[i] && !tree.Contains(p[0])) tree.Add(p[0]); }
        }
        var flags = new System.Collections.Generic.List<int>();
        for (int i = 1; i < tree.Count; i++) { int f = Flags((int)tree[i]); if (f >= 0) flags.Add(f); }
        return flags.ToArray();
    }
}
"@
