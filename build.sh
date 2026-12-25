#!/bin/sh
# Builds PCTuneUp.exe and its installer on Linux (needs Rust with the x86_64 and i686 pc-windows-gnu targets, mingw, nsis, python3-pil)
set -e
cd "$(dirname "$0")"
mkdir -p out
# The version comes from Cargo.toml, and what's new from RELEASE_NOTES.txt
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
python3 - <<'E'
from PIL import Image, ImageDraw
import math
n=1024; im=Image.new('RGBA',(n,n)); d=ImageDraw.Draw(im)
d.rounded_rectangle((40,40,984,984),210,fill=(0,95,184,255))
box=(210,230,814,834)
d.arc(box,140,400,fill=(64,140,214,255),width=92)
d.arc(box,140,320,fill=(255,255,255,255),width=92)
a=math.radians(320); c=(512,532); t=(c[0]+230*math.cos(a),c[1]+230*math.sin(a))
d.line((c,t),fill=(238,240,244,255),width=54)
d.ellipse((442,462,582,602),fill=(238,240,244,255))
im.resize((128,128),Image.LANCZOS).save('out/icon.png')
im.resize((256,256),Image.LANCZOS).save('out/app.ico',sizes=[(16,16),(24,24),(32,32),(48,48),(64,64),(256,256)])
w=Image.new('RGB',(656,1256),(0,70,140)); i=im.resize((400,400),Image.LANCZOS); w.paste(i,(128,380),i)
w.resize((164,314),Image.LANCZOS).save('out/side.bmp')
E
cat > out/app.manifest <<'E'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" name="PCTuneUp" type="win32"/>
  <dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="requireAdministrator" uiAccess="false"/></requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware></windowsSettings></application>
</assembly>
E
VC=$(echo "$V" | tr . ,)
cat > out/app.rc <<E
1 ICON "out/app.ico"
1 24 "out/app.manifest"
1 VERSIONINFO
FILEVERSION $VC,0
PRODUCTVERSION $VC,0
FILETYPE 0x1
{
  BLOCK "StringFileInfo" { BLOCK "040904b0" {
    VALUE "FileDescription", "PC Tune-Up"
    VALUE "ProductName", "PC Tune-Up"
    VALUE "FileVersion", "$V"
    VALUE "ProductVersion", "$V"
    VALUE "OriginalFilename", "PCTuneUp.exe"
  } }
  BLOCK "VarFileInfo" { VALUE "Translation", 0x409, 1200 }
}
E
for a in x86_64 i686; do
  $a-w64-mingw32-windres --preprocessor=gcc --preprocessor-arg=-E --preprocessor-arg=-xc -O coff -o out/app-$a.o out/app.rc
done
${BUILD64:-cargo build --release --target x86_64-pc-windows-gnu}
${BUILD32:-cargo build --release --target i686-pc-windows-gnu}
cp target/x86_64-pc-windows-gnu/release/PCTuneUp.exe out/PCTuneUp.exe
cp target/i686-pc-windows-gnu/release/PCTuneUp.exe out/PCTuneUp32.exe
makensis -V2 -INPUTCHARSET UTF8 -DVERSION="$V" setup.nsi
# What the app reads to see if there is an update. Publish it together with the installer.
python3 - "$V" <<'E'
import hashlib, json, sys
sha = hashlib.sha256(open('out/PC-Tune-Up-Setup.exe', 'rb').read()).hexdigest()
notes = open('RELEASE_NOTES.txt', encoding='utf-8').read().strip()
json.dump({'version': sys.argv[1], 'sha256': sha, 'notes': notes}, open('out/update.json', 'w', encoding='utf-8'), indent=2)
E
