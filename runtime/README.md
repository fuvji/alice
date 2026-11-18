# WebView2Loader.dll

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
