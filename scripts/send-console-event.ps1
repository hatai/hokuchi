# Gives Ctrl+C (0) or Ctrl+Break (1) to every process in the console of a process. Node can only end one.
# Usage: powershell -File scripts/send-console-event.ps1 <process id> <event>
param([uint32]$Process, [uint32]$ConsoleEvent)
$ErrorActionPreference = "Stop"
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class ConsoleEvents {
    delegate bool Handler(uint consoleEvent);

    [DllImport("kernel32.dll", SetLastError = true)] static extern bool FreeConsole();
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool AttachConsole(uint process);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetConsoleCtrlHandler(Handler handler, bool isAdded);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool GenerateConsoleCtrlEvent(uint consoleEvent, uint group);

    // The event also reaches this process, which must not end before it is sent.
    static readonly Handler ignore = _ => true;

    public static void Send(uint process, uint consoleEvent) {
        FreeConsole();
        if (!AttachConsole(process)) throw new Win32Exception();
        if (!SetConsoleCtrlHandler(ignore, true)) throw new Win32Exception();
        if (!GenerateConsoleCtrlEvent(consoleEvent, 0)) throw new Win32Exception();
    }
}
'@
[ConsoleEvents]::Send($Process, $ConsoleEvent)
