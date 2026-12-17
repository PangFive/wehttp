$ErrorActionPreference = "Stop"

$env:ANDROID_NDK_HOME = "D:\dev\android-sdk\ndk\28.2.13676358"
$CoreDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$OutDir = Join-Path $CoreDir "..\android_app\android\app\src\main\jniLibs"

Push-Location $CoreDir
try {
    cargo ndk -t arm64-v8a -t x86_64 -o $OutDir build --release
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
} finally {
    Pop-Location
}

Get-ChildItem -Recurse $OutDir -Filter "libreqscope_core.so" | ForEach-Object {
    "{0} : {1:N0} bytes" -f $_.FullName, $_.Length
}
