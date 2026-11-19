Option Explicit
' Console-free Alice launcher. The native executable is a Windows GUI app;
' WScript keeps this wrapper from opening a terminal window.
Dim fso, shell, root, exe, args, i
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
root = fso.GetParentFolderName(WScript.ScriptFullName)
exe = fso.BuildPath(root, "target\release\alice-app.exe")

If Not fso.FileExists(exe) Then
  shell.Run "cmd /c cd /d """ & root & """ && cargo build --release --workspace", 0, True
  If Not fso.FileExists(exe) Then
    MsgBox "Alice could not build. Run scripts\build.sh release in the project folder.", 16, "Alice"
    WScript.Quit 1
  End If
End If

args = ""
For i = 0 To WScript.Arguments.Count - 1
  args = args & " """ & Replace(WScript.Arguments(i), """", """""") & """"
Next
shell.Run """" & exe & """" & args, 1, False
