# WebView2Loader.dll and Alice icon

`alice.ico` is the app/window/shortcut icon: Alice's arc-and-dot mark with a
fully transparent background and no plate, disc or ring, stored as a multi-size
icon: 32-bit DIB frames at 16, 20, 24, 32, 40 and 48 px, and PNG-compressed
frames at 64, 128 and 256 px (36,628 bytes total). The mark runs
from white to iris with a soft dark under-stroke so it reads on both light and
dark taskbars. It is generated from the same mark as the website by
`scripts/make-icon.ps1`.
It is compiled into the app and written to `%LOCALAPPDATA%\Alice\alice.ico`
at startup so the window class, title bar and taskbar can load it without a
sidecar file next to the executable. `scripts/make-shortcut.ps1` and
`scripts/install.ps1` point their shortcuts at the same file. The installed
per-user copy lives at `%LOCALAPPDATA%\Alice\App\alice.ico`.

This loader is compiled into `Alice.exe` and written to
`%LOCALAPPDATA%\Alice\WebView2Loader-1.0.4314.35.dll` at startup.

It comes from Microsoft's official `Microsoft.Web.WebView2` NuGet package,
version **1.0.4314.35**, file `runtimes/win-x64/native/WebView2Loader.dll`.
It is redistributable under the WebView2 SDK licence.

The runtime itself (`msedgewebview2.exe` and its files) is not bundled. Alice
finds a complete installed **Microsoft Edge WebView2 Runtime** and passes its
folder to the loader. Install it from
<https://developer.microsoft.com/microsoft-edge/webview2/> if Alice reports
that the runtime is missing.
