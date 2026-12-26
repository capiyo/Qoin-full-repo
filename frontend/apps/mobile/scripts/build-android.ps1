[CmdletBinding()]
param([switch]$SkipPrebuild)
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$RepoRoot = "D:\Projects\Qoin"
$MobileDir = Join-Path $RepoRoot "frontend\apps\mobile"
$AndroidDir = Join-Path $MobileDir "android"
$KeystorePath = "D:\Projects\Future\qoin-upload.jks"
$PasswordCache = "D:\FutureBuild\credentials\qoin-keystore-password.dpapi"
$KeyAlias = "funzykey"
$OutputDir = "D:\QoinBuild"
$FinalApk = Join-Path $OutputDir ("Qoin-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".apk")
$GradleInit = Join-Path $OutputDir "qoin-signing.init.gradle"
$PlainPassword = $null
$SecurePassword = $null
$Bstr = [IntPtr]::Zero

function Stop-Build([string]$Message) { throw $Message }

try {
    Write-Host "=== QOIN ANDROID RELEASE BUILD ===" -ForegroundColor Cyan

    # Keep all Android build caches, SDK state, temporary files and package caches on D:.
    $BuildDrive = Get-PSDrive -Name D -PSProvider FileSystem -ErrorAction SilentlyContinue
    if (-not $BuildDrive) { Stop-Build "Required build drive D: is not available." }
    $FreeBuildGB = [math]::Round($BuildDrive.Free / 1GB, 2)
    if ($FreeBuildGB -lt 12) { Stop-Build "D: has only $FreeBuildGB GB free; at least 12 GB is required for an Android release build." }

    # Every dependency/cache/download location used by the Android build is rooted on D:.
    # The repository itself is also on D:, so node_modules and Android build outputs stay there.
    $GradleHome = "D:\GradleCache"
    $AndroidUserHome = "D:\AndroidUser"
    $TempHome = "D:\QoinTemp"
    $PnpmStore = "D:\PnpmStore"
    $PnpmCache = "D:\PnpmCache"
    $PnpmHome = "D:\PnpmHome"
    $CorepackHome = "D:\CorepackCache"
    $NpmCache = "D:\NpmCache"
    $ExpoHome = "D:\ExpoHome"
    $CacheHome = "D:\QoinCache"
    $SdkRoot = Join-Path "D:\AxonBuild" "android-sdk"
    $BuildDirectories = @(
        $OutputDir, $GradleHome, $AndroidUserHome, $TempHome, $PnpmStore,
        $PnpmCache, $PnpmHome, $CorepackHome, $NpmCache, $ExpoHome, $CacheHome, $SdkRoot
    )
    foreach ($Directory in $BuildDirectories) {
        New-Item -ItemType Directory -Force -Path $Directory | Out-Null
    }
    $SdkManagerCandidates = @(
        (Join-Path $SdkRoot "cmdline-tools\latest\bin\sdkmanager.bat"),
        (Join-Path $SdkRoot "cmdline-tools\bin\sdkmanager.bat"),
        (Join-Path $SdkRoot "tools\bin\sdkmanager.bat")
    )
    $SdkManager = $SdkManagerCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $SdkManager) {
        Stop-Build "Android SDK Command-line Tools are missing. Install Command-line Tools into $SdkRoot (D:) using Android Studio SDK Manager, then rerun this script."
    }

    $BuildEnvironment = @{
        GRADLE_USER_HOME = $GradleHome
        ANDROID_USER_HOME = $AndroidUserHome
        ANDROID_HOME = $SdkRoot
        ANDROID_SDK_ROOT = $SdkRoot
        ANDROID_EMULATOR_HOME = (Join-Path $AndroidUserHome "emulator")
        ANDROID_AVD_HOME = (Join-Path $AndroidUserHome "avd")
        TEMP = $TempHome
        TMP = $TempHome
        TMPDIR = $TempHome
        PNPM_HOME = $PnpmHome
        PNPM_STORE_DIR = $PnpmStore
        COREPACK_HOME = $CorepackHome
        npm_config_cache = $NpmCache
        NPM_CONFIG_CACHE = $NpmCache
        npm_config_tmp = $TempHome
        EXPO_HOME = $ExpoHome
        XDG_CACHE_HOME = $CacheHome
    }
    foreach ($Entry in $BuildEnvironment.GetEnumerator()) {
        [Environment]::SetEnvironmentVariable($Entry.Key, $Entry.Value, "User")
        Set-Item -Path ("Env:" + $Entry.Key) -Value $Entry.Value
    }
    foreach ($Directory in @((Join-Path $AndroidUserHome "emulator"), (Join-Path $AndroidUserHome "avd"))) {
        New-Item -ItemType Directory -Force -Path $Directory | Out-Null
    }
    Write-Host ("D: free space: {0:N2} GB" -f $FreeBuildGB)
    Write-Host "Gradle cache: $GradleHome"
    Write-Host "Android SDK: $SdkRoot"
    Write-Host "Temporary files: $TempHome"
    Write-Host "pnpm store/cache: $PnpmStore / $PnpmCache"

    # SDK Manager is explicitly rooted at D:. Install the Expo SDK 51 / RN 0.74
    # Android toolchain here so missing platform packages never fall back to C:.
    Write-Host "--- Accept Android SDK licenses and install required SDK packages on D: ---" -ForegroundColor Cyan
    1..30 | ForEach-Object { "y" } | & $SdkManager "--sdk_root=$SdkRoot" --licenses
    if ($LASTEXITCODE -ne 0) { Stop-Build "Android SDK license acceptance failed." }
    & $SdkManager "--sdk_root=$SdkRoot" --install "platform-tools" "platforms;android-34" "build-tools;34.0.0" "ndk;26.1.10909125" "cmake;3.22.1"
    if ($LASTEXITCODE -ne 0) { Stop-Build "Android SDK package installation failed. SDK Manager was directed to $SdkRoot on D:." }

    foreach ($Path in @($RepoRoot, $MobileDir, $KeystorePath, $PasswordCache)) {
        if (-not (Test-Path $Path)) { Stop-Build "Required path not found: $Path" }
    }
    foreach ($Command in @("node", "pnpm", "java")) {
        if (-not (Get-Command $Command -ErrorAction SilentlyContinue)) { Stop-Build "Required command '$Command' is not in PATH." }
    }

    $Config = Get-Content (Join-Path $MobileDir "app.json") -Raw | ConvertFrom-Json
    $PackageId = [string]$Config.expo.android.package
    if ([string]::IsNullOrWhiteSpace($PackageId)) { Stop-Build "Expo Android package ID is missing." }
    Write-Host "App: $($Config.expo.name)"
    Write-Host "Package ID: $PackageId"
    Write-Host "Signing alias: $KeyAlias"
    Write-Host "APK destination: $FinalApk"
    Write-Host "Preserving shared Funzy/Future Firebase Android identity: $PackageId" -ForegroundColor DarkGray

    New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
    $SdkRoot = $env:ANDROID_SDK_ROOT
    if (-not $SdkRoot) { $SdkRoot = $env:ANDROID_HOME }
    if (-not $SdkRoot) {
        $Candidate = Join-Path $env:LOCALAPPDATA "Android\Sdk"
        if (Test-Path $Candidate) { $SdkRoot = $Candidate }
    }
    if (-not $SdkRoot -or -not (Test-Path $SdkRoot)) { Stop-Build "Android SDK not found. Install Android Studio/SDK or set ANDROID_HOME / ANDROID_SDK_ROOT." }
    $env:ANDROID_HOME = $SdkRoot
    $env:ANDROID_SDK_ROOT = $SdkRoot
    Write-Host "Android SDK: $SdkRoot"

    $FirebaseVars = @("EXPO_PUBLIC_FIREBASE_API_KEY","EXPO_PUBLIC_FIREBASE_AUTH_DOMAIN","EXPO_PUBLIC_FIREBASE_PROJECT_ID","EXPO_PUBLIC_FIREBASE_STORAGE_BUCKET","EXPO_PUBLIC_FIREBASE_MESSAGING_SENDER_ID","EXPO_PUBLIC_FIREBASE_APP_ID")
    $MissingFirebase = @($FirebaseVars | Where-Object { -not [Environment]::GetEnvironmentVariable($_) })
    if ($MissingFirebase.Count -gt 0) { Write-Warning "Firebase values missing from this PowerShell session: $($MissingFirebase -join ', '). Firebase features may not initialize." }

    # Reuse the existing Windows-user DPAPI password cache. Never print the password.
    $EncryptedPassword = (Get-Content $PasswordCache -Raw).Trim()
    if (-not $EncryptedPassword) { Stop-Build "Signing password cache is empty." }
    $SecurePassword = ConvertTo-SecureString $EncryptedPassword
    $Bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($SecurePassword)
    $PlainPassword = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($Bstr)
    $env:FUTURE_ANDROID_KEYSTORE = $KeystorePath
    $env:FUTURE_ANDROID_KEYSTORE_PASSWORD = $PlainPassword
    $env:FUTURE_ANDROID_KEY_ALIAS = $KeyAlias
    $env:FUTURE_ANDROID_KEY_PASSWORD = $PlainPassword

    # Resolve/install the locked JavaScript workspace dependencies with pnpm's store
    # and npm/Corepack caches explicitly redirected to D:.
    Write-Host "--- Install locked workspace dependencies (D: caches) ---" -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        & pnpm install --frozen-lockfile --store-dir $PnpmStore
        if ($LASTEXITCODE -ne 0) { Stop-Build "pnpm install failed (exit $LASTEXITCODE)." }
    }
    finally { Pop-Location }

    Push-Location $MobileDir
    try {
        if (-not $SkipPrebuild -or -not (Test-Path $AndroidDir)) {
            Write-Host "--- Expo prebuild: Android ---" -ForegroundColor Cyan
            $PreviousCI = $env:CI
            $env:CI = "1"
            try { & pnpm exec expo prebuild --platform android }
            finally { $env:CI = $PreviousCI }
            if ($LASTEXITCODE -ne 0) { Stop-Build "Expo prebuild failed (exit $LASTEXITCODE)." }
        }

        # Expo SDK 51's generated settings.gradle resolves the React Native Gradle
        # plugin from the app root, which fails under pnpm's isolated node_modules.
        # Resolve it relative to react-native/package.json and keep only the
        # pluginManagement includeBuild (the generated file also adds a duplicate).
        $SettingsFile = Join-Path $AndroidDir "settings.gradle"
        if (-not (Test-Path $SettingsFile)) { Stop-Build "Generated Android settings.gradle is missing." }
        $SettingsText = [System.IO.File]::ReadAllText($SettingsFile)
        $BrokenInclude = 'includeBuild(new File(["node", "--print", "require.resolve(''@react-native/gradle-plugin/package.json'')"].execute(null, rootDir).text.trim()).getParentFile().toString())'
        $CorrectInclude = 'includeBuild(new File(["node", "--print", "require.resolve(''@react-native/gradle-plugin/package.json'', { paths: [require.resolve(''react-native/package.json'')] })"].execute(null, rootDir).text.trim()).getParentFile())'
        if ($SettingsText.Contains($BrokenInclude)) {
            $SettingsText = $SettingsText.Replace($BrokenInclude, $CorrectInclude)
        } elseif ($SettingsText -notmatch [regex]::Escape("require.resolve('@react-native/gradle-plugin/package.json', { paths: [require.resolve('react-native/package.json')] })")) {
            Stop-Build "Cannot locate the React Native Gradle plugin includeBuild statement in settings.gradle."
        }
        $SettingsLines = $SettingsText -split "`r?`n"
        $KeptPluginInclude = $false
        $FilteredSettingsLines = foreach ($Line in $SettingsLines) {
            if ($Line -match "includeBuild.*@react-native/gradle-plugin") {
                if (-not $KeptPluginInclude) {
                    $KeptPluginInclude = $true
                    $Line
                }
            } else {
                $Line
            }
        }
        if (-not $KeptPluginInclude) { Stop-Build "React Native Gradle plugin includeBuild statement was not found." }
        $SettingsText = $FilteredSettingsLines -join [Environment]::NewLine
        [System.IO.File]::WriteAllText($SettingsFile, $SettingsText, ([System.Text.UTF8Encoding]::new($false)))
        Write-Host "Patched Expo settings.gradle for pnpm React Native plugin resolution."

        $GradleWrapper = Join-Path $AndroidDir "gradlew.bat"
        if (-not (Test-Path $GradleWrapper)) { Stop-Build "Gradle wrapper not found: $GradleWrapper" }

        @'
allprojects {
    afterEvaluate { p ->
        if (p.plugins.hasPlugin("com.android.application")) {
            def androidExt = p.extensions.findByName("android")
            if (androidExt != null) {
                def env = System.getenv()
                def store = env.get("FUTURE_ANDROID_KEYSTORE")
                def storePass = env.get("FUTURE_ANDROID_KEYSTORE_PASSWORD")
                def alias = env.get("FUTURE_ANDROID_KEY_ALIAS")
                def keyPass = env.get("FUTURE_ANDROID_KEY_PASSWORD")
                if (!(store && storePass && alias && keyPass)) throw new GradleException("Qoin release signing environment is incomplete.")
                def signing = androidExt.signingConfigs.findByName("qoinRelease")
                if (signing == null) signing = androidExt.signingConfigs.create("qoinRelease")
                signing.storeFile = new File(store)
                signing.storePassword = storePass
                signing.keyAlias = alias
                signing.keyPassword = keyPass
                androidExt.buildTypes.getByName("release").signingConfig = signing
            }
        }
    }
}
'@ | ForEach-Object { [System.IO.File]::WriteAllText($GradleInit, $_ + [Environment]::NewLine, ([System.Text.UTF8Encoding]::new($false))) }

        Write-Host "--- Gradle release build ---" -ForegroundColor Cyan
        Push-Location $AndroidDir
        try {
            & $GradleWrapper --no-daemon -I $GradleInit :app:assembleRelease
            if ($LASTEXITCODE -ne 0) { Stop-Build "Gradle assembleRelease failed (exit $LASTEXITCODE)." }
        }
        finally { Pop-Location }
    }
    finally { Pop-Location }

    $BuiltApk = Join-Path $AndroidDir "app\build\outputs\apk\release\app-release.apk"
    if (-not (Test-Path $BuiltApk)) { Stop-Build "Build did not produce app-release.apk." }
    $BuildTools = Join-Path $SdkRoot "build-tools"
    $Aapt = Get-ChildItem $BuildTools -Directory -ErrorAction SilentlyContinue | Sort-Object Name -Descending | ForEach-Object { Join-Path $_.FullName "aapt.exe" } | Where-Object { Test-Path $_ } | Select-Object -First 1
    if ($Aapt) {
        $Badging = (& $Aapt dump badging $BuiltApk 2>&1) -join [Environment]::NewLine
        if ($Badging -notmatch ("package: name='" + [regex]::Escape($PackageId) + "'")) { Stop-Build "APK package ID verification failed. Expected $PackageId." }
    }
    Copy-Item $BuiltApk $FinalApk -Force
    $ApkSigner = Get-ChildItem $BuildTools -Directory -ErrorAction SilentlyContinue | Sort-Object Name -Descending | ForEach-Object { Join-Path $_.FullName "apksigner.bat" } | Where-Object { Test-Path $_ } | Select-Object -First 1
    if ($ApkSigner) {
        & $ApkSigner verify --verbose $FinalApk
        if ($LASTEXITCODE -ne 0) { Stop-Build "APK signature verification failed." }
    }
    $Result = Get-Item $FinalApk
    Write-Host "SUCCESS: Qoin APK created." -ForegroundColor Green
    Write-Host "APK: $($Result.FullName)"
    Write-Host ("Size: {0:N2} MB" -f ($Result.Length / 1MB))
}
catch {
    Write-Host "BUILD FAILED: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
finally {
    Remove-Item Env:FUTURE_ANDROID_KEYSTORE -ErrorAction SilentlyContinue
    Remove-Item Env:FUTURE_ANDROID_KEYSTORE_PASSWORD -ErrorAction SilentlyContinue
    Remove-Item Env:FUTURE_ANDROID_KEY_ALIAS -ErrorAction SilentlyContinue
    Remove-Item Env:FUTURE_ANDROID_KEY_PASSWORD -ErrorAction SilentlyContinue
    if ($Bstr -ne [IntPtr]::Zero) { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($Bstr) }
    if ($SecurePassword) { $SecurePassword.Dispose() }
    $PlainPassword = $null
}
