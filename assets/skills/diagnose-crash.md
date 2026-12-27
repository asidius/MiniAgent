---
name: diagnose-crash
description: Work out why a Windows program crashed, without changing anything.
---
1. Read the events: `Get-WinEvent -FilterHashtable @{LogName='Application';Id=1000,1001,1026} -MaxEvents 20 | Format-List TimeCreated,Message`.
2. Note faulting module, exception code, app and OS versions. Check for dumps in `$env:LOCALAPPDATA\CrashDumps`.
3. Check what changed recently (updates, drivers: `Get-HotFix`, System log).
4. Report cause, confidence and the smallest fix. Change nothing without asking.
