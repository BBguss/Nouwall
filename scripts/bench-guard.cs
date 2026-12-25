using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

// What bench.ps1 needs from Windows and PowerShell cannot ask for itself.
// Windows PowerShell 5.1 compiles this too, so only C# 5.
namespace NouwallBench
{
    public static class Native
    {
        [StructLayout(LayoutKind.Sequential)]
        struct LastInput { public uint Size; public uint Time; }

        [StructLayout(LayoutKind.Sequential)]
        struct PowerStatus { public byte Line; public byte Flag; public byte Percent; public byte Saver; public int Left; public int Full; }

        delegate bool EnumProc(IntPtr window, IntPtr param);

        [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LastInput info);
        [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
        [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
        [DllImport("shell32.dll")] static extern int SHQueryUserNotificationState(out int state);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowW(string name, string title);
        [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
        [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
        [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
        [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc callback, IntPtr param);
        [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr window);
        [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr window, uint attribute, out int value, int size);
        [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr process, uint kind);
        [DllImport("kernel32.dll")] static extern bool GetSystemPowerStatus(out PowerStatus status);
        [DllImport("powrprof.dll")] static extern uint PowerGetEffectiveOverlayScheme(out Guid scheme);
        [DllImport("kernel32.dll")] public static extern uint WTSGetActiveConsoleSessionId();

        public static uint LastInputTick()
        {
            LastInput info = new LastInput();
            info.Size = (uint)Marshal.SizeOf(typeof(LastInput));
            if (!GetLastInputInfo(ref info)) throw new InvalidOperationException("Windows does not say when the last input was.");
            return info.Time;
        }

        public static double IdleSeconds()
        {
            uint last = LastInputTick();
            return unchecked((uint)Environment.TickCount - last) / 1000.0;
        }

        // While the session is locked, and while Windows asks for permission,
        // another desktop gets the input and this one cannot be opened.
        public static bool Unlocked()
        {
            IntPtr desktop = OpenInputDesktop(0, false, 1);
            if (desktop == IntPtr.Zero) return false;
            CloseDesktop(desktop);
            return true;
        }

        // A full-screen program, a game or a presentation.
        public static bool FullScreen()
        {
            int state;
            return SHQueryUserNotificationState(out state) == 0 && state >= 2 && state <= 4;
        }

        // Process id of the nouwall that handles messages right now, or 0.
        public static uint Engine(uint timeout)
        {
            IntPtr window = FindWindowW("nouwall-controller", null);
            IntPtr result;
            if (window == IntPtr.Zero || SendMessageTimeoutW(window, 0, IntPtr.Zero, IntPtr.Zero, 2, timeout, out result) == IntPtr.Zero) return 0;
            uint process;
            GetWindowThreadProcessId(window, out process);
            return process;
        }

        public static bool SettingsOpen() { return FindWindowW("nouwall-settings", null) != IntPtr.Zero; }

        public static bool CloseSettings()
        {
            IntPtr window = FindWindowW("nouwall-settings", null);
            return window != IntPtr.Zero && PostMessageW(window, 0x10, IntPtr.Zero, IntPtr.Zero);
        }

        public static bool MaximizedWindow()
        {
            bool found = false;
            EnumWindows(delegate(IntPtr window, IntPtr param)
            {
                int cloaked;
                if (!IsWindowVisible(window) || !IsZoomed(window)) return true;
                if (DwmGetWindowAttribute(window, 14, out cloaked, 4) == 0 && cloaked != 0) return true;
                found = true;
                return false;
            }, IntPtr.Zero);
            return found;
        }

        // Mains power, battery percent (255: no battery), energy saver, power mode.
        public static object[] Power()
        {
            PowerStatus status;
            Guid mode;
            GetSystemPowerStatus(out status);
            if (PowerGetEffectiveOverlayScheme(out mode) != 0) mode = new Guid(1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
            return new object[] { status.Line == 1, (int)status.Percent, status.Saver == 1, mode.ToString() };
        }
    }

    public sealed class ProcessRow
    {
        public string Name; public int Id; public int Parent; public int Session;
        // 100 ns units: when it started, and the processor time it used since then.
        public long Created; public long Cpu;
        public long PrivateBytes; public long WorkingSetPrivate; public int Handles;
    }

    // The list Task Manager shows, in one quick call. Asking WMI for the threads
    // of all programs takes seconds and keeps the processor busy meanwhile.
    public static class Processes
    {
        [DllImport("ntdll.dll")] static extern int NtQuerySystemInformation(int kind, IntPtr buffer, int size, out int needed);

        delegate void Visitor(IntPtr row);

        static void Visit(Visitor visitor)
        {
            if (IntPtr.Size != 8) throw new PlatformNotSupportedException("This needs a 64-bit PowerShell.");
            int size = 1 << 20;
            while (true)
            {
                IntPtr buffer = Marshal.AllocHGlobal(size);
                try
                {
                    int needed;
                    int status = NtQuerySystemInformation(5, buffer, size, out needed);
                    if (status == unchecked((int)0xC0000004)) { size = Math.Max(size * 2, needed); continue; }
                    if (status != 0) throw new InvalidOperationException("Windows does not list the processes: " + status);
                    for (IntPtr row = buffer; ; row = IntPtr.Add(row, Marshal.ReadInt32(row)))
                    {
                        visitor(row);
                        if (Marshal.ReadInt32(row) == 0) return;
                    }
                }
                finally { Marshal.FreeHGlobal(buffer); }
            }
        }

        public static ProcessRow[] Read()
        {
            List<ProcessRow> list = new List<ProcessRow>();
            Visit(delegate(IntPtr row)
            {
                ProcessRow p = new ProcessRow();
                p.Id = (int)Marshal.ReadInt64(row, 0x50);
                if (p.Id == 0) return; // the idle time
                int length = Marshal.ReadInt16(row, 0x38) / 2;
                p.Name = length > 0 ? Marshal.PtrToStringUni(Marshal.ReadIntPtr(row, 0x40), length) : "";
                p.Parent = (int)Marshal.ReadInt64(row, 0x58);
                p.Session = Marshal.ReadInt32(row, 0x64);
                p.Created = Marshal.ReadInt64(row, 0x20);
                p.Cpu = Marshal.ReadInt64(row, 0x28) + Marshal.ReadInt64(row, 0x30);
                p.PrivateBytes = Marshal.ReadInt64(row, 0xC8);
                p.WorkingSetPrivate = Marshal.ReadInt64(row, 0x08);
                p.Handles = Marshal.ReadInt32(row, 0x60);
                list.Add(p);
            });
            return list.ToArray();
        }

        // How often each thread of these processes got the processor so far.
        public static Dictionary<string, long> Switches(int[] ids)
        {
            Dictionary<string, long> list = new Dictionary<string, long>();
            Visit(delegate(IntPtr row)
            {
                int id = (int)Marshal.ReadInt64(row, 0x50);
                if (id == 0 || Array.IndexOf(ids, id) < 0) return;
                int count = Marshal.ReadInt32(row, 0x04);
                for (int i = 0; i < count; i++)
                {
                    IntPtr thread = IntPtr.Add(row, 0x100 + 0x50 * i);
                    list[id + "/" + Marshal.ReadInt64(thread, 0x30) + "/" + Marshal.ReadInt64(thread, 0x10)] = (uint)Marshal.ReadInt32(thread, 0x40);
                }
            });
            return list;
        }
    }

    // Everything started inside ends together with this script, however it ends.
    public sealed class Job : IDisposable
    {
        [StructLayout(LayoutKind.Sequential)]
        struct Limits
        {
            public long ProcessTime; public long JobTime; public uint Flags; public UIntPtr MinWorkingSet; public UIntPtr MaxWorkingSet;
            public uint Processes; public UIntPtr Affinity; public uint Priority; public uint Scheduling;
            public ulong ReadCount; public ulong WriteCount; public ulong OtherCount; public ulong ReadBytes; public ulong WriteBytes; public ulong OtherBytes;
            public UIntPtr ProcessMemory; public UIntPtr JobMemory; public UIntPtr PeakProcessMemory; public UIntPtr PeakJobMemory;
        }

        [StructLayout(LayoutKind.Sequential)]
        struct Accounting
        {
            public long User; public long Kernel; public long PeriodUser; public long PeriodKernel;
            public uint PageFaults; public uint Total; public uint Active; public uint Terminated;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateJobObjectW(IntPtr security, string name);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr job, int kind, ref Limits limits, int size);
        [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
        [DllImport("kernel32.dll")] static extern bool QueryInformationJobObject(IntPtr job, int kind, out Accounting value, int size, IntPtr length);
        [DllImport("kernel32.dll")] static extern bool TerminateJobObject(IntPtr job, uint code);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);

        IntPtr handle;

        public Job()
        {
            handle = CreateJobObjectW(IntPtr.Zero, null);
            Limits limits = new Limits();
            limits.Flags = 0x2000; // end the processes when the last handle is closed
            if (handle == IntPtr.Zero || !SetInformationJobObject(handle, 9, ref limits, Marshal.SizeOf(typeof(Limits))))
                throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        }

        public void Add(IntPtr process)
        {
            if (!AssignProcessToJobObject(handle, process)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        }

        public uint Active()
        {
            Accounting value;
            if (handle == IntPtr.Zero || !QueryInformationJobObject(handle, 1, out value, Marshal.SizeOf(typeof(Accounting)), IntPtr.Zero)) return 0;
            return value.Active;
        }

        public void Dispose()
        {
            if (handle == IntPtr.Zero) return;
            TerminateJobObject(handle, 1);
            CloseHandle(handle);
            handle = IntPtr.Zero;
        }
    }

    // Watches the person and not the script: on its own thread, so a slow query
    // does not hide a key press. Keeps the display on while it lives.
    public sealed class Guard : IDisposable
    {
        delegate bool ConsoleHandler(uint kind);
        delegate uint PowerHandler(IntPtr context, uint type, IntPtr setting);

        [StructLayout(LayoutKind.Sequential)]
        struct Subscription { public PowerHandler Callback; public IntPtr Context; }

        [DllImport("kernel32.dll")] static extern bool SetConsoleCtrlHandler(ConsoleHandler handler, bool add);
        [DllImport("kernel32.dll")] static extern uint SetThreadExecutionState(uint state);
        [DllImport("powrprof.dll")] static extern uint PowerSettingRegisterNotification(ref Guid setting, uint flags, ref Subscription recipient, out IntPtr handle);
        [DllImport("powrprof.dll")] static extern uint PowerSettingUnregisterNotification(IntPtr handle);

        readonly ManualResetEvent finished = new ManualResetEvent(false);
        readonly ManualResetEvent ready = new ManualResetEvent(false);
        readonly ConsoleHandler console;
        readonly Thread thread;
        Subscription subscription;
        IntPtr registration;
        volatile bool armed;
        volatile int display = 1;
        uint tick;
        string stopped;

        public bool KeepsDisplayOn { get; private set; }
        public bool DisplayOn { get { return display != 0; } }
        // Why the script has to stop, or null.
        public string Stopped { get { return Volatile.Read(ref stopped); } }

        public Guard()
        {
            console = OnConsole;
            SetConsoleCtrlHandler(console, true);
            subscription.Callback = OnPower;
            Guid state = new Guid("6fe69556-704a-47a0-8f24-c28d936fda47");
            if (PowerSettingRegisterNotification(ref state, 2, ref subscription, out registration) != 0) registration = IntPtr.Zero;
            thread = new Thread(Watch);
            thread.IsBackground = true;
            thread.Start();
            ready.WaitOne(5000);
        }

        // From here on every input stops the script. The time of the last input
        // comes from the caller, so none can slip in between.
        public void Arm(uint lastInput) { tick = lastInput; armed = true; }

        void Stop(string reason) { Interlocked.CompareExchange(ref stopped, reason, null); }

        void Watch()
        {
            // The request belongs to this thread and ends with it.
            KeepsDisplayOn = SetThreadExecutionState(0x80000003) != 0;
            ready.Set();
            while (!finished.WaitOne(50))
            {
                if (!armed || Stopped != null) continue;
                if (Native.LastInputTick() != tick) Stop("laptop in use");
                else if (!Native.Unlocked()) Stop("the session was locked or Windows asked for permission");
                else if (!DisplayOn) Stop("the display went off");
            }
            SetThreadExecutionState(0x80000000);
        }

        uint OnPower(IntPtr context, uint type, IntPtr setting)
        {
            if (setting != IntPtr.Zero) display = Marshal.ReadInt32(setting, 20);
            return 0;
        }

        bool OnConsole(uint kind)
        {
            Stop(kind <= 1 ? "Ctrl+C" : "the console window was closed");
            // After Ctrl+C the script goes on by itself, to put everything back.
            // A closed window ends the process when this returns.
            if (kind > 1) finished.WaitOne(15000);
            return true;
        }

        public void Dispose()
        {
            finished.Set();
            thread.Join(2000);
            if (registration != IntPtr.Zero) PowerSettingUnregisterNotification(registration);
            registration = IntPtr.Zero;
            SetConsoleCtrlHandler(console, false);
        }
    }

    [ComImport, Guid("B92B56A9-8B55-4E14-9A89-0199BBB6F93B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IDesktopWallpaper
    {
        void SetWallpaper([MarshalAs(UnmanagedType.LPWStr)] string monitor, [MarshalAs(UnmanagedType.LPWStr)] string file);
        [return: MarshalAs(UnmanagedType.LPWStr)] string GetWallpaper([MarshalAs(UnmanagedType.LPWStr)] string monitor);
        [return: MarshalAs(UnmanagedType.LPWStr)] string GetMonitorDevicePathAt(uint index);
        uint GetMonitorDevicePathCount();
        void GetMonitorRECT([MarshalAs(UnmanagedType.LPWStr)] string monitor, IntPtr rect);
        void SetBackgroundColor(uint color);
        uint GetBackgroundColor();
        void SetPosition(int position);
        int GetPosition();
        void SetSlideshow(IntPtr items);
        IntPtr GetSlideshow();
        void SetSlideshowOptions(int options, uint tick);
        void GetSlideshowOptions(out int options, out uint tick);
        void AdvanceSlideshow([MarshalAs(UnmanagedType.LPWStr)] string monitor, int direction);
        int GetStatus();
        void Enable([MarshalAs(UnmanagedType.Bool)] bool enable);
    }

    // The normal Windows wallpaper.
    public static class Wallpaper
    {
        static IDesktopWallpaper Open()
        {
            return (IDesktopWallpaper)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("C2CF3110-460E-4FC1-B9D0-8A1C0C9CC4BD")));
        }

        public static string[] Monitors()
        {
            IDesktopWallpaper desktop = Open();
            List<string> list = new List<string>();
            uint count = desktop.GetMonitorDevicePathCount();
            for (uint i = 0; i < count; i++) list.Add(desktop.GetMonitorDevicePathAt(i));
            return list.ToArray();
        }

        public static string File(string monitor) { return Open().GetWallpaper(monitor) ?? ""; }
        public static int Position() { return Open().GetPosition(); }
        public static uint Color() { return Open().GetBackgroundColor(); }
        public static bool Slideshow() { return (Open().GetStatus() & 2) != 0; }

        public static void Set(string monitor, string file)
        {
            // No file means a plain colour. The earlier picture stays on record, as
            // it does when somebody chooses a colour in the settings of Windows.
            if (file.Length > 0) Open().SetWallpaper(monitor, file);
            else Open().Enable(false);
        }

        public static void SetPosition(int position) { Open().SetPosition(position); }
        public static void SetColor(uint color) { Open().SetBackgroundColor(color); }
    }
}
