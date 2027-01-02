[CmdletBinding()]
param([switch]$SkipPrebuild)
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$RepoRoot = "D:\Projects\Qoin"
$MobileDir = Join-Path $RepoRoot "frontend\apps\mobile"
$AndroidDir = Join-Path $MobileDir "android"
$KeystorePath = "D:\Projects\Future\funspot-upload.jks"
$PasswordCache = "D:\FutureBuild\credentials\funspot-keystore-password.dpapi"
$KeyAlias = "funzykey"
$OutputDir = "D:\QoinBuild"
$FinalApk = Join-Path $OutputDir ("Qoin-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".apk")
$GradleInit = Join-Path $OutputDir "qoin-signing.init.gradle"
$PlainPassword = $null
$SecurePassword = $null
$Bstr = [IntPtr]::Zero
$PreviousNodeOptions = $env:NODE_OPTIONS
# Metro and React Native codegen execute in Node child processes during release bundling.
$env:NODE_OPTIONS = "--max-old-space-size=1536"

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
    $PnpmHome = "D:\PnpmHome"
    $CorepackHome = "D:\CorepackCache"
    $NpmCache = "D:\NpmCache"
    $ExpoHome = "D:\ExpoHome"
    $CacheHome = "D:\QoinCache"
    $VirtualStoreDir = "D:\QoinDeps"
    $SdkRoot = Join-Path "D:\AxonBuild" "android-sdk"
    $BuildDirectories = @(
        $OutputDir, $GradleHome, $AndroidUserHome, $TempHome, $PnpmStore,
        $PnpmHome, $CorepackHome, $NpmCache, $ExpoHome, $CacheHome, $VirtualStoreDir, $SdkRoot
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
        npm_config_tmp = $TempHome
        npm_config_virtual_store_dir = $VirtualStoreDir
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
    Write-Host "pnpm store: $PnpmStore; shared tool cache: $CacheHome"

    foreach ($Path in @($RepoRoot, $MobileDir, $KeystorePath, $PasswordCache)) {
        if (-not (Test-Path $Path)) { Stop-Build "Required path not found: $Path" }
    }
    foreach ($Command in @("node", "pnpm", "java")) {
        if (-not (Get-Command $Command -ErrorAction SilentlyContinue)) { Stop-Build "Required command '$Command' is not in PATH." }
    }

    # SDK Manager is explicitly rooted at D:. Install the Expo SDK 51 / RN 0.74
    # Android toolchain here so missing platform packages never fall back to C:.
    Write-Host "--- Accept Android SDK licenses and install required SDK packages on D: ---" -ForegroundColor Cyan
    1..30 | ForEach-Object { "y" } | & $SdkManager "--sdk_root=$SdkRoot" --licenses
    if ($LASTEXITCODE -ne 0) { Stop-Build "Android SDK license acceptance failed." }
    & $SdkManager "--sdk_root=$SdkRoot" --install "platform-tools" "platforms;android-34" "build-tools;34.0.0" "ndk;26.1.10909125" "cmake;3.22.1"
    if ($LASTEXITCODE -ne 0) { Stop-Build "Android SDK package installation failed. SDK Manager was directed to $SdkRoot on D:." }

    $Config = Get-Content (Join-Path $MobileDir "app.json") -Raw | ConvertFrom-Json
    $PackageId = [string]$Config.expo.android.package
    if ([string]::IsNullOrWhiteSpace($PackageId)) { Stop-Build "Expo Android package ID is missing." }
    Write-Host "App: $($Config.expo.name)"
    Write-Host "Package ID: $PackageId"
    Write-Host "Signing alias: $KeyAlias"
    Write-Host "APK destination: $FinalApk"
    Write-Host "Preserving shared Funzy/Future Firebase Android identity: $PackageId" -ForegroundColor DarkGray

    New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
    $SdkRoot = Join-Path "D:\AxonBuild" "android-sdk"
    if ($env:ANDROID_SDK_ROOT -ne $SdkRoot -or $env:ANDROID_HOME -ne $SdkRoot) {
        Stop-Build "Android SDK environment drift detected. This build is restricted to $SdkRoot on D:."
    }
    if (-not (Test-Path $SdkRoot)) { Stop-Build "Android SDK not found on D: at $SdkRoot." }
    Write-Host "Android SDK: $SdkRoot"

    # Build configuration comes only from the process environment.
    # Do not load mode-specific .env or .env.example files.
    Write-Host "Using explicitly supplied process environment; no .env files are loaded."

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
        & pnpm install --frozen-lockfile --prod=false --store-dir $PnpmStore
        if ($LASTEXITCODE -ne 0) { Stop-Build "pnpm install failed (exit $LASTEXITCODE)." }
    }
    finally { Pop-Location }

    Push-Location $MobileDir
    try {
        $BabelPresetPath = (& node --print "require.resolve('babel-preset-expo')" 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or -not $BabelPresetPath -or -not (Test-Path $BabelPresetPath)) {
            Stop-Build "babel-preset-expo is not resolvable from the mobile app after pnpm install."
        }
        Write-Host "Verified Babel preset: $BabelPresetPath" -ForegroundColor DarkGray

        $MetroConfigPath = Join-Path $MobileDir "metro.config.js"
        if (-not (Test-Path $MetroConfigPath)) {
            Stop-Build "Metro configuration is missing: $MetroConfigPath"
        }
        $MetroCheck = (& node -e "const c=require('./metro.config.js'); console.log(JSON.stringify({symlinks:c.resolver.unstable_enableSymlinks,virtualStore:c.watchFolders.includes(process.env.npm_config_virtual_store_dir),runtime:c.resolver.extraNodeModules['@babel/runtime']}))" 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or -not $MetroCheck) {
            Stop-Build "Metro pnpm resolver configuration could not be loaded: $MetroCheck"
        }
        Write-Host "Verified Metro pnpm resolver: $MetroCheck" -ForegroundColor DarkGray

        Write-Host "--- Synchronize canonical Qoin icon assets ---" -ForegroundColor Cyan
        & pnpm qoin:assets
        if ($LASTEXITCODE -ne 0) { Stop-Build "Qoin icon synchronization failed (exit $LASTEXITCODE)." }

        if (-not $SkipPrebuild -or -not (Test-Path $AndroidDir)) {
            Write-Host "--- Expo prebuild: Android ---" -ForegroundColor Cyan
            $PreviousCI = $env:CI
            $env:CI = "1"
            try { & pnpm exec expo prebuild --platform android }
            finally { $env:CI = $PreviousCI }
            if ($LASTEXITCODE -ne 0) { Stop-Build "Expo prebuild failed (exit $LASTEXITCODE)." }
        }
        # Balance Node and Gradle memory on constrained Windows build machines.
        $GradlePropertiesPath = Join-Path $AndroidDir "gradle.properties"
        if (-not (Test-Path $GradlePropertiesPath)) { Stop-Build "Generated Gradle properties are missing: $GradlePropertiesPath" }
        $GradlePropertiesContent = [System.IO.File]::ReadAllText($GradlePropertiesPath)
        # Balance Node and Gradle memory on constrained Windows build machines.
        $GradlePropertiesPath = Join-Path $AndroidDir "gradle.properties"
        if (-not (Test-Path $GradlePropertiesPath)) { Stop-Build "Generated Gradle properties are missing: $GradlePropertiesPath" }
        $GradlePropertiesContent = [System.IO.File]::ReadAllText($GradlePropertiesPath)
        $GradleLines = [System.Collections.Generic.List[string]]::new()
        $HasGradleHeap = $false
        $HasJetifier = $false
        foreach ($GradleLine in ($GradlePropertiesContent -split "`r?`n")) {
            if ($GradleLine -match '^org\.gradle\.jvmargs=') {
                $GradleLines.Add("org.gradle.jvmargs=-Xmx768m -XX:MaxMetaspaceSize=384m -Dfile.encoding=UTF-8")
                $HasGradleHeap = $true
            } elseif ($GradleLine -match '^android\.enableJetifier=') {
                $GradleLines.Add("android.enableJetifier=false")
                $HasJetifier = $true
            } elseif ($GradleLine -match '^(org\.gradle\.workers\.max|org\.gradle\.parallel|kotlin\.daemon\.jvmargs|kotlin\.compiler\.execution\.strategy|kotlin\.incremental|org\.gradle\.vfs\.watch)=') {
                continue
            } else {
                $GradleLines.Add($GradleLine)
            }
        }
        if (-not $HasGradleHeap) { $GradleLines.Add("org.gradle.jvmargs=-Xmx768m -XX:MaxMetaspaceSize=384m -Dfile.encoding=UTF-8") }
        if (-not $HasJetifier) { $GradleLines.Add("android.enableJetifier=false") }
        $GradleLines.Add("org.gradle.workers.max=1")
        $GradleLines.Add("org.gradle.parallel=false")
        $GradleLines.Add("kotlin.compiler.execution.strategy=in-process")
        $GradleLines.Add("kotlin.incremental=false")
        $GradleLines.Add("org.gradle.vfs.watch=false")
        [System.IO.File]::WriteAllLines($GradlePropertiesPath, $GradleLines, ([System.Text.UTF8Encoding]::new($false)))
        Write-Host "Configured Node heap=1536 MB; Gradle heap=768 MB; one Gradle worker." -ForegroundColor DarkGray

        
        # Resolve the installed React Native Gradle plugin from this app's Node
        # resolution context, then canonicalize pnpm's symlink to its real path.
        # Gradle composite builds must include the actual package build directory.
        $SettingsFile = Join-Path $AndroidDir "settings.gradle"
        if (-not (Test-Path $SettingsFile)) { Stop-Build "Generated Android settings.gradle is missing." }
        $PluginPackageJson = (& node --print "require.resolve('@react-native/gradle-plugin/package.json')" 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or -not $PluginPackageJson -or -not (Test-Path $PluginPackageJson)) {
            Stop-Build "Cannot resolve installed @react-native/gradle-plugin/package.json from $MobileDir. pnpm dependencies are incomplete."
        }
        $PluginBuildDirectory = (Resolve-Path (Split-Path $PluginPackageJson -Parent)).Path.Replace('\', '/')
        $CorrectInclude = "  includeBuild('$PluginBuildDirectory')"
        $SettingsText = [System.IO.File]::ReadAllText($SettingsFile)
        $SettingsLines = $SettingsText -split "`r?`n"
        $KeptPluginInclude = $false
        $FilteredSettingsLines = foreach ($Line in $SettingsLines) {
            if ($Line -match "includeBuild.*@react-native/gradle-plugin") {
                if (-not $KeptPluginInclude) {
                    $KeptPluginInclude = $true
                    $CorrectInclude
                }
            } else {
                $Line
            }
        }
        if (-not $KeptPluginInclude) {
            Stop-Build "React Native Gradle plugin includeBuild statement was not found in generated settings.gradle."
        }
        $SettingsText = $FilteredSettingsLines -join [Environment]::NewLine

        # The pluginManagement include makes the React Native settings plugin
        # available to settings.gradle. A second root-level composite include is
        # required for buildscript classpath dependency substitution
        # (AGP/Kotlin/RN Gradle plugin) used by the Expo SDK 51 template.
        $RootProjectInclude = "includeBuild('$PluginBuildDirectory')"
        $HasRootProjectInclude = $false
        foreach ($SettingsLine in $SettingsText.Split([char]10)) {
            if ($SettingsLine.TrimEnd([char]13).StartsWith('includeBuild(')) {
                $HasRootProjectInclude = $true
                break
            }
        }
        if (-not $HasRootProjectInclude) {
            $SettingsText = $SettingsText.TrimEnd() + [Environment]::NewLine + $RootProjectInclude + [Environment]::NewLine
        }
        [System.IO.File]::WriteAllText($SettingsFile, $SettingsText, ([System.Text.UTF8Encoding]::new($false)))
        Write-Host "Patched Expo settings.gradle to include the resolved pnpm React Native Gradle plugin: $PluginBuildDirectory"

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
    $env:NODE_OPTIONS = $PreviousNodeOptions
}
) {
            $GradlePropertiesContent = [regex]::Replace($GradlePropertiesContent, '(?m)^org\.gradle\.jvmargs=.*
        # Resolve the installed React Native Gradle plugin from this app's Node
        # resolution context, then canonicalize pnpm's symlink to its real path.
        # Gradle composite builds must include the actual package build directory.
        $SettingsFile = Join-Path $AndroidDir "settings.gradle"
        if (-not (Test-Path $SettingsFile)) { Stop-Build "Generated Android settings.gradle is missing." }
        $PluginPackageJson = (& node --print "require.resolve('@react-native/gradle-plugin/package.json')" 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or -not $PluginPackageJson -or -not (Test-Path $PluginPackageJson)) {
            Stop-Build "Cannot resolve installed @react-native/gradle-plugin/package.json from $MobileDir. pnpm dependencies are incomplete."
        }
        $PluginBuildDirectory = (Resolve-Path (Split-Path $PluginPackageJson -Parent)).Path.Replace('\', '/')
        $CorrectInclude = "  includeBuild('$PluginBuildDirectory')"
        $SettingsText = [System.IO.File]::ReadAllText($SettingsFile)
        $SettingsLines = $SettingsText -split "`r?`n"
        $KeptPluginInclude = $false
        $FilteredSettingsLines = foreach ($Line in $SettingsLines) {
            if ($Line -match "includeBuild.*@react-native/gradle-plugin") {
                if (-not $KeptPluginInclude) {
                    $KeptPluginInclude = $true
                    $CorrectInclude
                }
            } else {
                $Line
            }
        }
        if (-not $KeptPluginInclude) {
            Stop-Build "React Native Gradle plugin includeBuild statement was not found in generated settings.gradle."
        }
        $SettingsText = $FilteredSettingsLines -join [Environment]::NewLine

        # The pluginManagement include makes the React Native settings plugin
        # available to settings.gradle. A second root-level composite include is
        # required for buildscript classpath dependency substitution
        # (AGP/Kotlin/RN Gradle plugin) used by the Expo SDK 51 template.
        $RootProjectInclude = "includeBuild('$PluginBuildDirectory')"
        $HasRootProjectInclude = $false
        foreach ($SettingsLine in $SettingsText.Split([char]10)) {
            if ($SettingsLine.TrimEnd([char]13).StartsWith('includeBuild(')) {
                $HasRootProjectInclude = $true
                break
            }
        }
        if (-not $HasRootProjectInclude) {
            $SettingsText = $SettingsText.TrimEnd() + [Environment]::NewLine + $RootProjectInclude + [Environment]::NewLine
        }
        [System.IO.File]::WriteAllText($SettingsFile, $SettingsText, ([System.Text.UTF8Encoding]::new($false)))
        Write-Host "Patched Expo settings.gradle to include the resolved pnpm React Native Gradle plugin: $PluginBuildDirectory"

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
, 'org.gradle.jvmargs=-Xmx768m -XX:MaxMetaspaceSize=384m -Dfile.encoding=UTF-8')
        } else {
            $GradlePropertiesContent += "`r`norg.gradle.jvmargs=-Xmx768m -XX:MaxMetaspaceSize=384m -Dfile.encoding=UTF-8"
        }
        if ($GradlePropertiesContent -match '(?m)^android\.enableJetifier=.*
        # Resolve the installed React Native Gradle plugin from this app's Node
        # resolution context, then canonicalize pnpm's symlink to its real path.
        # Gradle composite builds must include the actual package build directory.
        $SettingsFile = Join-Path $AndroidDir "settings.gradle"
        if (-not (Test-Path $SettingsFile)) { Stop-Build "Generated Android settings.gradle is missing." }
        $PluginPackageJson = (& node --print "require.resolve('@react-native/gradle-plugin/package.json')" 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or -not $PluginPackageJson -or -not (Test-Path $PluginPackageJson)) {
            Stop-Build "Cannot resolve installed @react-native/gradle-plugin/package.json from $MobileDir. pnpm dependencies are incomplete."
        }
        $PluginBuildDirectory = (Resolve-Path (Split-Path $PluginPackageJson -Parent)).Path.Replace('\', '/')
        $CorrectInclude = "  includeBuild('$PluginBuildDirectory')"
        $SettingsText = [System.IO.File]::ReadAllText($SettingsFile)
        $SettingsLines = $SettingsText -split "`r?`n"
        $KeptPluginInclude = $false
        $FilteredSettingsLines = foreach ($Line in $SettingsLines) {
            if ($Line -match "includeBuild.*@react-native/gradle-plugin") {
                if (-not $KeptPluginInclude) {
                    $KeptPluginInclude = $true
                    $CorrectInclude
                }
            } else {
                $Line
            }
        }
        if (-not $KeptPluginInclude) {
            Stop-Build "React Native Gradle plugin includeBuild statement was not found in generated settings.gradle."
        }
        $SettingsText = $FilteredSettingsLines -join [Environment]::NewLine

        # The pluginManagement include makes the React Native settings plugin
        # available to settings.gradle. A second root-level composite include is
        # required for buildscript classpath dependency substitution
        # (AGP/Kotlin/RN Gradle plugin) used by the Expo SDK 51 template.
        $RootProjectInclude = "includeBuild('$PluginBuildDirectory')"
        $HasRootProjectInclude = $false
        foreach ($SettingsLine in $SettingsText.Split([char]10)) {
            if ($SettingsLine.TrimEnd([char]13).StartsWith('includeBuild(')) {
                $HasRootProjectInclude = $true
                break
            }
        }
        if (-not $HasRootProjectInclude) {
            $SettingsText = $SettingsText.TrimEnd() + [Environment]::NewLine + $RootProjectInclude + [Environment]::NewLine
        }
        [System.IO.File]::WriteAllText($SettingsFile, $SettingsText, ([System.Text.UTF8Encoding]::new($false)))
        Write-Host "Patched Expo settings.gradle to include the resolved pnpm React Native Gradle plugin: $PluginBuildDirectory"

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
) {
            $GradlePropertiesContent = [regex]::Replace($GradlePropertiesContent, '(?m)^android\.enableJetifier=.*
        # Resolve the installed React Native Gradle plugin from this app's Node
        # resolution context, then canonicalize pnpm's symlink to its real path.
        # Gradle composite builds must include the actual package build directory.
        $SettingsFile = Join-Path $AndroidDir "settings.gradle"
        if (-not (Test-Path $SettingsFile)) { Stop-Build "Generated Android settings.gradle is missing." }
        $PluginPackageJson = (& node --print "require.resolve('@react-native/gradle-plugin/package.json')" 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or -not $PluginPackageJson -or -not (Test-Path $PluginPackageJson)) {
            Stop-Build "Cannot resolve installed @react-native/gradle-plugin/package.json from $MobileDir. pnpm dependencies are incomplete."
        }
        $PluginBuildDirectory = (Resolve-Path (Split-Path $PluginPackageJson -Parent)).Path.Replace('\', '/')
        $CorrectInclude = "  includeBuild('$PluginBuildDirectory')"
        $SettingsText = [System.IO.File]::ReadAllText($SettingsFile)
        $SettingsLines = $SettingsText -split "`r?`n"
        $KeptPluginInclude = $false
        $FilteredSettingsLines = foreach ($Line in $SettingsLines) {
            if ($Line -match "includeBuild.*@react-native/gradle-plugin") {
                if (-not $KeptPluginInclude) {
                    $KeptPluginInclude = $true
                    $CorrectInclude
                }
            } else {
                $Line
            }
        }
        if (-not $KeptPluginInclude) {
            Stop-Build "React Native Gradle plugin includeBuild statement was not found in generated settings.gradle."
        }
        $SettingsText = $FilteredSettingsLines -join [Environment]::NewLine

        # The pluginManagement include makes the React Native settings plugin
        # available to settings.gradle. A second root-level composite include is
        # required for buildscript classpath dependency substitution
        # (AGP/Kotlin/RN Gradle plugin) used by the Expo SDK 51 template.
        $RootProjectInclude = "includeBuild('$PluginBuildDirectory')"
        $HasRootProjectInclude = $false
        foreach ($SettingsLine in $SettingsText.Split([char]10)) {
            if ($SettingsLine.TrimEnd([char]13).StartsWith('includeBuild(')) {
                $HasRootProjectInclude = $true
                break
            }
        }
        if (-not $HasRootProjectInclude) {
            $SettingsText = $SettingsText.TrimEnd() + [Environment]::NewLine + $RootProjectInclude + [Environment]::NewLine
        }
        [System.IO.File]::WriteAllText($SettingsFile, $SettingsText, ([System.Text.UTF8Encoding]::new($false)))
        Write-Host "Patched Expo settings.gradle to include the resolved pnpm React Native Gradle plugin: $PluginBuildDirectory"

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
, 'android.enableJetifier=false')
        } else {
            $GradlePropertiesContent += "`r`nandroid.enableJetifier=false"
        }
        $GradlePropertiesContent = [regex]::Replace($GradlePropertiesContent, '(?m)^org\.gradle\.workers\.max=.*\r?\n?', '')
        $GradlePropertiesContent = [regex]::Replace($GradlePropertiesContent, '(?m)^org\.gradle\.parallel=.*\r?\n?', '')
        $GradlePropertiesContent = [regex]::Replace($GradlePropertiesContent, '(?m)^kotlin\.daemon\.jvmargs=.*\r?\n?', '')
        $GradlePropertiesContent = [regex]::Replace($GradlePropertiesContent, '(?m)^kotlin\.compiler\.execution\.strategy=.*\r?\n?', '')
        $GradlePropertiesContent = [regex]::Replace($GradlePropertiesContent, '(?m)^kotlin\.incremental=.*\r?\n?', '')
        $GradlePropertiesContent += "`r`norg.gradle.workers.max=1`r`norg.gradle.parallel=false`r`nkotlin.compiler.execution.strategy=in-process`r`nkotlin.incremental=false`r`norg.gradle.vfs.watch=false`r`n"
        [System.IO.File]::WriteAllText($GradlePropertiesPath, $GradlePropertiesContent, ([System.Text.UTF8Encoding]::new($false)))
        Write-Host "Configured Node heap=1536 MB; Gradle heap=768 MB; one Gradle worker." -ForegroundColor DarkGray

        # Resolve the installed React Native Gradle plugin from this app's Node
        # resolution context, then canonicalize pnpm's symlink to its real path.
        # Gradle composite builds must include the actual package build directory.
        $SettingsFile = Join-Path $AndroidDir "settings.gradle"
        if (-not (Test-Path $SettingsFile)) { Stop-Build "Generated Android settings.gradle is missing." }
        $PluginPackageJson = (& node --print "require.resolve('@react-native/gradle-plugin/package.json')" 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or -not $PluginPackageJson -or -not (Test-Path $PluginPackageJson)) {
            Stop-Build "Cannot resolve installed @react-native/gradle-plugin/package.json from $MobileDir. pnpm dependencies are incomplete."
        }
        $PluginBuildDirectory = (Resolve-Path (Split-Path $PluginPackageJson -Parent)).Path.Replace('\', '/')
        $CorrectInclude = "  includeBuild('$PluginBuildDirectory')"
        $SettingsText = [System.IO.File]::ReadAllText($SettingsFile)
        $SettingsLines = $SettingsText -split "`r?`n"
        $KeptPluginInclude = $false
        $FilteredSettingsLines = foreach ($Line in $SettingsLines) {
            if ($Line -match "includeBuild.*@react-native/gradle-plugin") {
                if (-not $KeptPluginInclude) {
                    $KeptPluginInclude = $true
                    $CorrectInclude
                }
            } else {
                $Line
            }
        }
        if (-not $KeptPluginInclude) {
            Stop-Build "React Native Gradle plugin includeBuild statement was not found in generated settings.gradle."
        }
        $SettingsText = $FilteredSettingsLines -join [Environment]::NewLine

        # The pluginManagement include makes the React Native settings plugin
        # available to settings.gradle. A second root-level composite include is
        # required for buildscript classpath dependency substitution
        # (AGP/Kotlin/RN Gradle plugin) used by the Expo SDK 51 template.
        $RootProjectInclude = "includeBuild('$PluginBuildDirectory')"
        $HasRootProjectInclude = $false
        foreach ($SettingsLine in $SettingsText.Split([char]10)) {
            if ($SettingsLine.TrimEnd([char]13).StartsWith('includeBuild(')) {
                $HasRootProjectInclude = $true
                break
            }
        }
        if (-not $HasRootProjectInclude) {
            $SettingsText = $SettingsText.TrimEnd() + [Environment]::NewLine + $RootProjectInclude + [Environment]::NewLine
        }
        [System.IO.File]::WriteAllText($SettingsFile, $SettingsText, ([System.Text.UTF8Encoding]::new($false)))
        Write-Host "Patched Expo settings.gradle to include the resolved pnpm React Native Gradle plugin: $PluginBuildDirectory"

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
