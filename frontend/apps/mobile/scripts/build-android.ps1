[CmdletBinding()]
param(
    [ValidateSet("apk", "aab", "both")]
    [string]$Artifact = "apk",
    [switch]$SkipClean,
    [switch]$SkipPrebuild
)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$MobileRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$RepoRoot = (Resolve-Path (Join-Path $MobileRoot "..\\..\\..")).Path
$BuildRoot = "D:\\FutureBuild"
$env:GRADLE_USER_HOME = Join-Path $BuildRoot "gradle"
$env:npm_config_cache = Join-Path $BuildRoot "npm"
$env:TEMP = Join-Path $BuildRoot "tmp"
$env:TMP = $env:TEMP
$env:EXPO_NO_TELEMETRY = "1"
# Keep Expo's Gradle configuration deterministic for native builds.
if ([string]::IsNullOrWhiteSpace($env:NODE_ENV)) { $env:NODE_ENV = "production" }
function Write-Step([string]$Message) {
    Write-Host ("[{0}] {1}" -f (Get-Date -Format "HH:mm:ss"), $Message) -ForegroundColor Cyan
}
function Ensure-Directory([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { New-Item -ItemType Directory -Path $Path -Force | Out-Null }
}
function Remove-GeneratedPath([string]$Path) {
    if (Test-Path -LiteralPath $Path) {
        Remove-Item -LiteralPath $Path -Recurse -Force
    }
}
# Discover an existing Android SDK or install the command-line tools and required
# platform packages automatically. Keep the SDK and downloads outside the repo.
function Install-AndroidSdk([string]$SdkRoot) {
    Write-Step "Android SDK not found; installing Android command-line tools to $SdkRoot."
    Ensure-Directory $SdkRoot
    $toolsParent = Join-Path $SdkRoot "cmdline-tools"
    $latestTools = Join-Path $toolsParent "latest"
    $sdkManager = Join-Path $latestTools "bin\sdkmanager.bat"
    if (-not (Test-Path -LiteralPath $sdkManager -PathType Leaf)) {
        $downloadRoot = Join-Path $BuildRoot "downloads"
        $extractRoot = Join-Path $downloadRoot "android-command-line-tools"
        $archive = Join-Path $downloadRoot "commandlinetools-win-15859902_latest.zip"
        Ensure-Directory $downloadRoot
        Remove-GeneratedPath $extractRoot
        Write-Step "Downloading official Android command-line tools."
        Invoke-WebRequest -Uri "https://dl.google.com/android/repository/commandlinetools-win-15859902_latest.zip" -OutFile $archive -UseBasicParsing
        $archiveHash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($archiveHash -ne "90ae805d20434428bffcb699c290860f19bb5f66a67e6b330067e3de801fb04a") {
            throw "Android command-line tools checksum validation failed; refusing to install the downloaded archive."
        }
        Expand-Archive -LiteralPath $archive -DestinationPath $extractRoot -Force
        $downloadedManager = Get-ChildItem -LiteralPath $extractRoot -Filter "sdkmanager.bat" -File -Recurse | Select-Object -First 1
        if (-not $downloadedManager) { throw "Android command-line tools archive did not contain sdkmanager.bat." }
        $downloadedTools = Split-Path (Split-Path $downloadedManager.FullName -Parent) -Parent
        Ensure-Directory $latestTools
        Copy-Item -Path (Join-Path $downloadedTools "*") -Destination $latestTools -Recurse -Force
    }
    if (-not (Test-Path -LiteralPath $sdkManager -PathType Leaf)) { throw "Android SDK Manager installation failed: $sdkManager" }
    $env:ANDROID_HOME = $SdkRoot
    $env:ANDROID_SDK_ROOT = $SdkRoot
    Write-Step "Accepting Android SDK licenses automatically."
    $licenseAnswers = 1..30 | ForEach-Object { "y" }
    $licenseAnswers | & $sdkManager "--sdk_root=$SdkRoot" "--licenses" | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "Android SDK license acceptance failed with exit code $LASTEXITCODE." }
    Write-Step "Installing Android platform-tools, Android 35 platform, and build-tools 35.0.0."
    & $sdkManager "--sdk_root=$SdkRoot" "platform-tools" "platforms;android-35" "build-tools;35.0.0" | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "Android SDK package installation failed with exit code $LASTEXITCODE." }
    if (-not (Test-Path (Join-Path $SdkRoot "platform-tools") -PathType Container) -or
        -not (Test-Path (Join-Path $SdkRoot "platforms\android-35") -PathType Container) -or
        -not (Test-Path (Join-Path $SdkRoot "build-tools\35.0.0") -PathType Container)) {
        throw "Android SDK installation finished without all required platform packages."
    }
    return (Resolve-Path -LiteralPath $SdkRoot).Path
}

$sdkCandidates = @(
    $env:ANDROID_SDK_ROOT,
    $env:ANDROID_HOME,
    (Join-Path $env:LOCALAPPDATA "Android\Sdk"),
    (Join-Path $env:USERPROFILE "AppData\Local\Android\Sdk"),
    "D:\AxonBuild\android-sdk",
    "D:\Android\Sdk",
    "C:\Android\Sdk"
) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | Select-Object -Unique
$AndroidSdkPath = $null
foreach ($candidate in $sdkCandidates) {
    if ((Test-Path -LiteralPath $candidate -PathType Container) -and
        (Test-Path -LiteralPath (Join-Path $candidate "platform-tools") -PathType Container)) {
        $AndroidSdkPath = (Resolve-Path -LiteralPath $candidate).Path
        break
    }
}
if (-not $AndroidSdkPath) {
    $AndroidSdkPath = Install-AndroidSdk (Join-Path $BuildRoot "android-sdk")
} else {
    $env:ANDROID_HOME = $AndroidSdkPath
    $env:ANDROID_SDK_ROOT = $AndroidSdkPath
    $sdkManager = Join-Path $AndroidSdkPath "cmdline-tools\latest\bin\sdkmanager.bat"
    if (Test-Path -LiteralPath $sdkManager -PathType Leaf) {
        Write-Step "Using existing Android SDK manager at $sdkManager."
        Write-Step "Accepting Android SDK licenses automatically."
        $licenseAnswers = 1..30 | ForEach-Object { "y" }
        $licenseAnswers | & $sdkManager "--sdk_root=$AndroidSdkPath" "--licenses" | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Android SDK license acceptance failed with exit code $LASTEXITCODE." }
        Write-Step "Verifying required Android SDK packages."
        & $sdkManager "--sdk_root=$AndroidSdkPath" "platform-tools" "platforms;android-35" "build-tools;35.0.0" | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Android SDK package verification/installation failed with exit code $LASTEXITCODE." }
    } else {
        # Gradle can use an installed SDK without sdkmanager. Do not install a
        # second SDK merely because this optional management tool is absent.
        $requiredPackages = @(
            (Join-Path $AndroidSdkPath "platform-tools\adb.exe"),
            (Join-Path $AndroidSdkPath "platforms\android-35"),
            (Join-Path $AndroidSdkPath "build-tools\35.0.0")
        )
        $missingPackages = @($requiredPackages | Where-Object { -not (Test-Path -LiteralPath $_) })
        if ($missingPackages.Count -gt 0) {
            throw "Existing Android SDK found at '$AndroidSdkPath', but required build components are missing: $($missingPackages -join ', '). Install them into this SDK with Android Studio, then rerun. This script will not download or replace your SDK."
        }
        Write-Step "Reusing existing Android SDK at $AndroidSdkPath (no SDK download needed)."
    }
}
$env:ANDROID_HOME = $AndroidSdkPath
$env:ANDROID_SDK_ROOT = $AndroidSdkPath
$DefaultKeystore = Join-Path $RepoRoot "funspot-upload.jks"

Write-Step "Preparing D-drive build directories and caches."
foreach ($path in @($BuildRoot, $env:GRADLE_USER_HOME, $env:npm_config_cache, $env:TEMP)) { Ensure-Directory $path }

# Signing credentials are loaded non-interactively from the process environment
# or the current Windows user's DPAPI-protected cache. Never prompt during builds.
$CredentialDirectory = Join-Path $BuildRoot "credentials"
$CredentialFile = Join-Path $CredentialDirectory "funspot-keystore-password.dpapi"
Ensure-Directory $CredentialDirectory

Write-Step "Checking Android signing identity."
$Keystore = if ($env:FUTURE_ANDROID_KEYSTORE) { $env:FUTURE_ANDROID_KEYSTORE } else { $DefaultKeystore }
$Alias = if ($env:FUTURE_ANDROID_KEY_ALIAS) { $env:FUTURE_ANDROID_KEY_ALIAS } else { "funzykey" }
if (-not (Test-Path -LiteralPath $Keystore -PathType Leaf)) {
    throw "Original signing keystore not found at '$Keystore'. Keep 'funspot-upload.jks' in the Future repository root. Do not generate a replacement key."
}
Write-Step "Selecting APK signing mode."
$UseDebugSigning = $false
if ([string]::IsNullOrWhiteSpace($env:FUTURE_ANDROID_KEYSTORE_PASSWORD)) {
    if (Test-Path -LiteralPath $CredentialFile -PathType Leaf) {
        try {
            $encryptedPassword = (Get-Content -LiteralPath $CredentialFile -Raw).Trim()
            if ([string]::IsNullOrWhiteSpace($encryptedPassword)) { throw "Credential cache is empty." }
            $securePassword = ConvertTo-SecureString -String $encryptedPassword -ErrorAction Stop
            $env:FUTURE_ANDROID_KEYSTORE_PASSWORD = [System.Net.NetworkCredential]::new("", $securePassword).Password
        } catch {
            Write-Step "Upload-key cache unavailable; building with standard Android debug signing."
            $UseDebugSigning = $true
        }
    } else {
        Write-Step "No upload-key cache; building with standard Android debug signing."
        $UseDebugSigning = $true
    }
} else {
    # Use explicitly supplied credentials for this process only. Do not serialize
    # SecureString values; Windows PowerShell and PowerShell 7 differ here.
    Write-Step "Using the supplied upload-signing credential for this build."
}
if (-not $UseDebugSigning) {
    if ([string]::IsNullOrWhiteSpace($env:FUTURE_ANDROID_KEYSTORE_PASSWORD)) { throw "Android upload signing credential resolved to an empty value." }
    if (-not $env:FUTURE_ANDROID_KEY_PASSWORD) { $env:FUTURE_ANDROID_KEY_PASSWORD = $env:FUTURE_ANDROID_KEYSTORE_PASSWORD }
    $env:FUTURE_ANDROID_KEY_ALIAS = $Alias
    $env:FUTURE_ANDROID_KEYSTORE = $Keystore
}

Push-Location $MobileRoot
try {
    Write-Step "Validating mobile app configuration."
    $appConfig = Get-Content -Raw "app.json" | ConvertFrom-Json
    $applicationId = $appConfig.expo.android.package
    if ($applicationId -ne "com.tech.Funzy") {
        throw "Expected Android applicationId com.tech.Funzy for the reused Firebase registration; app.json currently has '$applicationId'."
    }

    if (-not $SkipClean) {
        Write-Step "Cleaning generated Android and Expo build outputs."
        foreach ($relative in @("android\\app\\build", "android\\build", "android\\.gradle", ".expo", ".turbo", "node_modules\\.cache", "android\\app\\.cxx")) {
            Remove-GeneratedPath (Join-Path $MobileRoot $relative)
        }
    }

    Write-Step "Checking Expo and Firebase mobile dependencies."
    $expoCli = "node_modules\\expo\\bin\\cli"
    $firebasePlugin = "node_modules\\@react-native-firebase\\app\\app.plugin.js"
    $mobilePackage = Get-Content -Raw "package.json" | ConvertFrom-Json
    $installedExpoPackage = "node_modules\\expo\\package.json"
    $installedExpoVersion = if (Test-Path $installedExpoPackage) { (Get-Content -Raw $installedExpoPackage | ConvertFrom-Json).version } else { $null }
    $expectedExpoRange = $mobilePackage.dependencies.expo.TrimStart([char[]]@("~", "^"))
    $expoVersionMismatch = $installedExpoVersion -ne $expectedExpoRange
    if (-not (Test-Path $expoCli) -or -not (Test-Path $firebasePlugin) -or $expoVersionMismatch) {
        Write-Step "Synchronizing mobile dependencies with package.json (npm cache is on D:)."
        npm.cmd install --prefix $MobileRoot --include=dev --no-audit --no-fund --loglevel=error --cache $env:npm_config_cache
        $npmExitCode = $LASTEXITCODE
        if ($npmExitCode -ne 0) { throw "Mobile dependency installation failed with exit code $npmExitCode." }
    }
    if (-not (Test-Path $firebasePlugin)) {
        throw "Firebase Expo config plugin is missing after dependency installation: '$firebasePlugin'."
    }

    if (-not $SkipPrebuild -or -not (Test-Path "android\gradlew.bat")) {
        Write-Step "Generating the native Android project with Expo."
        npx.cmd expo prebuild --platform android --no-install
        if ($LASTEXITCODE -ne 0) { throw "Expo prebuild failed with exit code $LASTEXITCODE" }
    }

    # React Native Gradle must treat the mobile workspace as the JS project root.
    # The Android app module lives at <mobile>/android/app, so ../.. is the
    # directory containing this app's package.json and node_modules. Expo
    # prebuild regenerates build.gradle, therefore enforce this on every run.
    $reactGradleFile = Join-Path $MobileRoot "android\app\build.gradle"
    if (-not (Test-Path -LiteralPath $reactGradleFile -PathType Leaf)) {
        throw "Missing generated React Native Gradle file: $reactGradleFile"
    }
    $reactGradle = Get-Content -LiteralPath $reactGradleFile -Raw
    $reactGradle = $reactGradle.Replace(
        'def projectRoot = rootDir.getAbsoluteFile().getParentFile().getAbsolutePath()',
        'def projectRoot = projectDir.getParentFile().getParentFile().getAbsolutePath()'
    )
    if (-not $reactGradle.Contains('react {')) {
        throw "Could not locate React Native react { } configuration in $reactGradleFile"
    }
    # Expo's custom-folder layout requires an absolute projectRoot derived from
    # the Android app module. Relative Gradle file() paths are resolved against
    # Gradle's root project and can incorrectly select frontend/ in this monorepo.
    $reactGradle = [regex]::Replace(
        $reactGradle,
        '(?m)^\s*root\s*=\s*file\("\.\./\.\."\)\s*
    Set-Content -LiteralPath $reactGradleFile -Value $reactGradle -NoNewline
    Write-Step "Pinned React Native and Metro project root to $MobileRoot."
    # Expo prebuild can leave launcher assets in both PNG and WebP formats
    # when a native project is reused with -SkipPrebuild. Android resource
    # merging treats equal resource names across extensions as duplicates.
    # app.json points at a PNG source, so retain PNG launchers and remove only
    # same-name WebP duplicates from generated mipmap density directories.
    $mipmapRoot = Join-Path $MobileRoot "android\\app\\src\\main\\res"
    if (Test-Path -LiteralPath $mipmapRoot -PathType Container) {
        $removedLauncherDuplicates = 0
        Get-ChildItem -LiteralPath $mipmapRoot -Directory -Filter "mipmap-*" | ForEach-Object {
            $densityDirectory = $_.FullName
            Get-ChildItem -LiteralPath $densityDirectory -File -Filter "ic_launcher*.webp" | ForEach-Object {
                $pngCounterpart = [System.IO.Path]::ChangeExtension($_.FullName, ".png")
                if (Test-Path -LiteralPath $pngCounterpart -PathType Leaf) {
                    Remove-Item -LiteralPath $_.FullName -Force
                    $removedLauncherDuplicates++
                }
            }
        }
        if ($removedLauncherDuplicates -gt 0) {
            Write-Step "Removed $removedLauncherDuplicates stale WebP launcher duplicates; keeping the configured PNG icons."
        }
    }

    # Gradle does not reliably inherit Android Studio SDK discovery on Windows.
    # Persist the SDK path in the generated project for every Gradle invocation.
    $sdkPathForGradle = $env:ANDROID_HOME.Replace("\", "/")
    Set-Content -LiteralPath (Join-Path $MobileRoot "android\local.properties") -Value "sdk.dir=$sdkPathForGradle" -Encoding ASCII
    Write-Step "Configured Android SDK at $env:ANDROID_HOME."

    # React Native 0.76 and Expo SDK 52 use AndroidX dependencies. Running
    # Jetifier against react-android's large AAR needlessly duplicates the
    # transform and was exhausting the default Gradle heap on Windows.
    # Persist conservative, D-drive-friendly Gradle settings after prebuild.
    $gradlePropertiesPath = Join-Path $MobileRoot "android\\gradle.properties"
    $gradleProperties = if (Test-Path -LiteralPath $gradlePropertiesPath) {
        @(Get-Content -LiteralPath $gradlePropertiesPath)
    } else { @() }
    $requiredGradleProperties = [ordered]@{
        "org.gradle.jvmargs" = "-Xmx3g -XX:MaxMetaspaceSize=1g -Dfile.encoding=UTF-8"
        "org.gradle.workers.max" = "2"
        "org.gradle.parallel" = "false"
        "android.useAndroidX" = "true"
        "android.enableJetifier" = "false"
        # Expo/RN read this Gradle property when generating the app module's
        # defaultConfig. app.json alone can be overridden by the template.
        "android.minSdkVersion" = "24"
    }
    foreach ($property in $requiredGradleProperties.GetEnumerator()) {
        $pattern = "^\\s*" + [regex]::Escape($property.Key) + "\\s*="
        $matchingLine = -1
        for ($i = 0; $i -lt $gradleProperties.Count; $i++) {
            if ($gradleProperties[$i] -match $pattern) { $matchingLine = $i; break }
        }
        $line = "$($property.Key)=$($property.Value)"
        if ($matchingLine -ge 0) { $gradleProperties[$matchingLine] = $line }
        else { $gradleProperties += $line }
    }
    Set-Content -LiteralPath $gradlePropertiesPath -Value $gradleProperties -Encoding ASCII
    Write-Step "Configured Gradle heap, worker limits, AndroidX, minSdkVersion 24 and disabled redundant Jetifier transforms."

    # Expo SDK 52 resolves Kotlin 1.9.25. expo-modules-core enables Compose,
    # so pin its compiler extension to the matching 1.5.15 release.
    $expoCoreGradle = Join-Path $MobileRoot "node_modules\expo-modules-core\android\build.gradle"
    if (-not (Test-Path -LiteralPath $expoCoreGradle -PathType Leaf)) {
        throw "Missing expo-modules-core Android Gradle file: $expoCoreGradle"
    }
    $expoCoreBuild = Get-Content -LiteralPath $expoCoreGradle -Raw
    if ($expoCoreBuild -match "(?s)composeOptions\s*\{") {
        $expoCoreBuild = [regex]::Replace(
            $expoCoreBuild,
            "(?s)composeOptions\s*\{[^}]*\}",
            'composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }',
            1
        )
    } elseif ($expoCoreBuild -match "(?s)(buildFeatures\s*\{[^}]*compose\s+true[^}]*\})") {
        $expoCoreBuild = [regex]::Replace(
            $expoCoreBuild,
            "(?s)(buildFeatures\s*\{[^}]*compose\s+true[^}]*\})",
            '$1' + [Environment]::NewLine + '    composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }',
            1
        )
    } else {
        throw "Could not locate Compose-enabled buildFeatures in expo-modules-core; refusing to suppress Kotlin compatibility checks."
    }
    Set-Content -LiteralPath $expoCoreGradle -Value $expoCoreBuild -NoNewline
    Write-Step "Aligned expo-modules-core Compose Compiler 1.5.15 with Kotlin 1.9.25."

    # Expo's generated adaptive icon references this drawable even when the
    # app config supplies only a backgroundColor. Recreate it after every prebuild.
    $launcherDrawableDirectory = Join-Path $MobileRoot "android\app\src\main\res\drawable"
    Ensure-Directory $launcherDrawableDirectory
    $launcherBackground = Join-Path $launcherDrawableDirectory "ic_launcher_background.xml"
    @'
<shape xmlns:android="http://schemas.android.com/apk/res/android" android:shape="rectangle">
    <solid android:color="#0E1612" />
</shape>
'@ | Set-Content -LiteralPath $launcherBackground -Encoding UTF8
    Write-Step "Generated the missing adaptive launcher background drawable."

    # Expo's splashscreen drawable references this named color. Some SDK 52
    # prebuild configurations emit the drawable without emitting colors.xml,
    # which makes AAPT resource linking fail. Preserve other generated colors.
    $valuesDirectory = Join-Path $MobileRoot "android\app\src\main\res\values"
    Ensure-Directory $valuesDirectory
    $colorsFile = Join-Path $valuesDirectory "colors.xml"
    if (Test-Path -LiteralPath $colorsFile -PathType Leaf) {
        $colorsXml = Get-Content -LiteralPath $colorsFile -Raw
        if ($colorsXml -notmatch 'name\s*=\s*"splashscreen_background"') {
            if ($colorsXml -notmatch '(?s)</resources>') {
                throw "Generated Android colors.xml has no resources closing element: $colorsFile"
            }
            $colorsXml = [regex]::Replace(
                $colorsXml,
                '(?s)</resources>',
                '    <color name="splashscreen_background">#0E1612</color>' + [Environment]::NewLine + '</resources>',
                1
            )
            Set-Content -LiteralPath $colorsFile -Value $colorsXml -Encoding UTF8
        }
    } else {
        @'
<resources>
    <color name="splashscreen_background">#0E1612</color>
</resources>
'@ | Set-Content -LiteralPath $colorsFile -Encoding UTF8
    }
    Write-Step "Generated the missing splash-screen background color resource."

    if (-not $UseDebugSigning) {
    Write-Step "Configuring release signing for the Android build."
    $gradleFile = Join-Path $MobileRoot "android\\app\\build.gradle"
    if (-not (Test-Path $gradleFile)) { throw "Missing generated Gradle file: $gradleFile" }
    $gradle = Get-Content -Raw $gradleFile

    if ($gradle -notmatch "FUTURE_FUNSPOT_RELEASE_SIGNING") {
        $signingBlock = @'

    // FUTURE_FUNSPOT_RELEASE_SIGNING: credentials are read from process environment only.
    signingConfigs {
        release {
            storeFile file(System.getenv("FUTURE_ANDROID_KEYSTORE"))
            storePassword System.getenv("FUTURE_ANDROID_KEYSTORE_PASSWORD")
            keyAlias System.getenv("FUTURE_ANDROID_KEY_ALIAS")
            keyPassword System.getenv("FUTURE_ANDROID_KEY_PASSWORD")
        }
    }
'@
        if ($gradle -notmatch "(?m)^\s*buildTypes\s*\{") { throw "Could not locate Gradle buildTypes block; refusing unsafe edit." }
        $gradle = [regex]::Replace($gradle, "(?m)^(\s*)buildTypes\s*\{", ($signingBlock + [Environment]::NewLine + '$1buildTypes {'), 1)
    }

    $releasePattern = "(?s)(buildTypes\s*\{.*?\brelease\s*\{.*?)(signingConfig\s+signingConfigs\.(?:debug|release))"
    if ([regex]::IsMatch($gradle, $releasePattern)) {
        $gradle = [regex]::Replace($gradle, $releasePattern, '$1signingConfig signingConfigs.release', 1)
    } else {
        $releaseOpen = "(?s)(buildTypes\s*\{.*?\brelease\s*\{)"
        if (-not [regex]::IsMatch($gradle, $releaseOpen)) { throw "Could not locate release buildType in Gradle file." }
        $gradle = [regex]::Replace($gradle, $releaseOpen, ('$1' + [Environment]::NewLine + '            signingConfig signingConfigs.release'), 1)
    }
    Set-Content -LiteralPath $gradleFile -Value $gradle -NoNewline
    }

    Push-Location (Join-Path $MobileRoot "android")
    try {
        if ($Artifact -in @("apk", "both")) {
            if ($UseDebugSigning) {
                Write-Step "Building installable debug-signed APK with Gradle."
                .\\gradlew.bat --no-daemon :app:assembleDebug --console=plain
            } else {
                Write-Step "Building upload-key-signed release APK with Gradle."
                .\\gradlew.bat --no-daemon :app:assembleRelease --console=plain
            }
            if ($LASTEXITCODE -ne 0) { throw "APK build failed: $LASTEXITCODE" }
        }
        if ($Artifact -in @("aab", "both")) {
            Write-Step "Building signed release AAB with Gradle."
            .\\gradlew.bat --no-daemon :app:bundleRelease --console=plain
            if ($LASTEXITCODE -ne 0) { throw "AAB build failed: $LASTEXITCODE" }
        }
        Write-Step "Verifying generated release artifacts."
        if ($Artifact -in @("apk", "both")) {
            if ($UseDebugSigning) {
                $apk = Join-Path (Get-Location) "app\\build\\outputs\\apk\\debug\\app-debug.apk"
            } else {
                $apk = Join-Path (Get-Location) "app\\build\\outputs\\apk\\release\\app-release.apk"
            }
            if (-not (Test-Path $apk)) { throw "APK output missing: $apk" }
            Write-Host "Built: $apk" -ForegroundColor Green
            if ($UseDebugSigning) {
                Write-Host "APK is installable for testing; it is not signed with the Funspot upload key." -ForegroundColor Yellow
            }
        }
        if ($Artifact -in @("aab", "both")) {
            $aab = Join-Path (Get-Location) "app\\build\\outputs\\bundle\\release\\app-release.aab"
            if (-not (Test-Path $aab)) { throw "AAB output missing: $aab" }
            Write-Host "Built: $aab" -ForegroundColor Green
        }
    } finally { Pop-Location }
} finally {
    Write-Step "Clearing signing secrets from the process environment."
    Remove-Item Env:FUTURE_ANDROID_KEYSTORE_PASSWORD -ErrorAction SilentlyContinue
    Remove-Item Env:FUTURE_ANDROID_KEY_PASSWORD -ErrorAction SilentlyContinue
    Pop-Location
}
,
        '    root = new File(projectRoot)'
    )
    if (-not [regex]::IsMatch($reactGradle, '(?m)^\s*root\s*=\s*new File\(projectRoot\)\s*
    Set-Content -LiteralPath $reactGradleFile -Value $reactGradle -NoNewline
    Write-Step "Pinned React Native and Metro project root to $MobileRoot."
    # Expo prebuild can leave launcher assets in both PNG and WebP formats
    # when a native project is reused with -SkipPrebuild. Android resource
    # merging treats equal resource names across extensions as duplicates.
    # app.json points at a PNG source, so retain PNG launchers and remove only
    # same-name WebP duplicates from generated mipmap density directories.
    $mipmapRoot = Join-Path $MobileRoot "android\\app\\src\\main\\res"
    if (Test-Path -LiteralPath $mipmapRoot -PathType Container) {
        $removedLauncherDuplicates = 0
        Get-ChildItem -LiteralPath $mipmapRoot -Directory -Filter "mipmap-*" | ForEach-Object {
            $densityDirectory = $_.FullName
            Get-ChildItem -LiteralPath $densityDirectory -File -Filter "ic_launcher*.webp" | ForEach-Object {
                $pngCounterpart = [System.IO.Path]::ChangeExtension($_.FullName, ".png")
                if (Test-Path -LiteralPath $pngCounterpart -PathType Leaf) {
                    Remove-Item -LiteralPath $_.FullName -Force
                    $removedLauncherDuplicates++
                }
            }
        }
        if ($removedLauncherDuplicates -gt 0) {
            Write-Step "Removed $removedLauncherDuplicates stale WebP launcher duplicates; keeping the configured PNG icons."
        }
    }

    # Gradle does not reliably inherit Android Studio SDK discovery on Windows.
    # Persist the SDK path in the generated project for every Gradle invocation.
    $sdkPathForGradle = $env:ANDROID_HOME.Replace("\", "/")
    Set-Content -LiteralPath (Join-Path $MobileRoot "android\local.properties") -Value "sdk.dir=$sdkPathForGradle" -Encoding ASCII
    Write-Step "Configured Android SDK at $env:ANDROID_HOME."

    # React Native 0.76 and Expo SDK 52 use AndroidX dependencies. Running
    # Jetifier against react-android's large AAR needlessly duplicates the
    # transform and was exhausting the default Gradle heap on Windows.
    # Persist conservative, D-drive-friendly Gradle settings after prebuild.
    $gradlePropertiesPath = Join-Path $MobileRoot "android\\gradle.properties"
    $gradleProperties = if (Test-Path -LiteralPath $gradlePropertiesPath) {
        @(Get-Content -LiteralPath $gradlePropertiesPath)
    } else { @() }
    $requiredGradleProperties = [ordered]@{
        "org.gradle.jvmargs" = "-Xmx3g -XX:MaxMetaspaceSize=1g -Dfile.encoding=UTF-8"
        "org.gradle.workers.max" = "2"
        "org.gradle.parallel" = "false"
        "android.useAndroidX" = "true"
        "android.enableJetifier" = "false"
        # Expo/RN read this Gradle property when generating the app module's
        # defaultConfig. app.json alone can be overridden by the template.
        "android.minSdkVersion" = "24"
    }
    foreach ($property in $requiredGradleProperties.GetEnumerator()) {
        $pattern = "^\\s*" + [regex]::Escape($property.Key) + "\\s*="
        $matchingLine = -1
        for ($i = 0; $i -lt $gradleProperties.Count; $i++) {
            if ($gradleProperties[$i] -match $pattern) { $matchingLine = $i; break }
        }
        $line = "$($property.Key)=$($property.Value)"
        if ($matchingLine -ge 0) { $gradleProperties[$matchingLine] = $line }
        else { $gradleProperties += $line }
    }
    Set-Content -LiteralPath $gradlePropertiesPath -Value $gradleProperties -Encoding ASCII
    Write-Step "Configured Gradle heap, worker limits, AndroidX, minSdkVersion 24 and disabled redundant Jetifier transforms."

    # Expo SDK 52 resolves Kotlin 1.9.25. expo-modules-core enables Compose,
    # so pin its compiler extension to the matching 1.5.15 release.
    $expoCoreGradle = Join-Path $MobileRoot "node_modules\expo-modules-core\android\build.gradle"
    if (-not (Test-Path -LiteralPath $expoCoreGradle -PathType Leaf)) {
        throw "Missing expo-modules-core Android Gradle file: $expoCoreGradle"
    }
    $expoCoreBuild = Get-Content -LiteralPath $expoCoreGradle -Raw
    if ($expoCoreBuild -match "(?s)composeOptions\s*\{") {
        $expoCoreBuild = [regex]::Replace(
            $expoCoreBuild,
            "(?s)composeOptions\s*\{[^}]*\}",
            'composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }',
            1
        )
    } elseif ($expoCoreBuild -match "(?s)(buildFeatures\s*\{[^}]*compose\s+true[^}]*\})") {
        $expoCoreBuild = [regex]::Replace(
            $expoCoreBuild,
            "(?s)(buildFeatures\s*\{[^}]*compose\s+true[^}]*\})",
            '$1' + [Environment]::NewLine + '    composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }',
            1
        )
    } else {
        throw "Could not locate Compose-enabled buildFeatures in expo-modules-core; refusing to suppress Kotlin compatibility checks."
    }
    Set-Content -LiteralPath $expoCoreGradle -Value $expoCoreBuild -NoNewline
    Write-Step "Aligned expo-modules-core Compose Compiler 1.5.15 with Kotlin 1.9.25."

    # Expo's generated adaptive icon references this drawable even when the
    # app config supplies only a backgroundColor. Recreate it after every prebuild.
    $launcherDrawableDirectory = Join-Path $MobileRoot "android\app\src\main\res\drawable"
    Ensure-Directory $launcherDrawableDirectory
    $launcherBackground = Join-Path $launcherDrawableDirectory "ic_launcher_background.xml"
    @'
<shape xmlns:android="http://schemas.android.com/apk/res/android" android:shape="rectangle">
    <solid android:color="#0E1612" />
</shape>
'@ | Set-Content -LiteralPath $launcherBackground -Encoding UTF8
    Write-Step "Generated the missing adaptive launcher background drawable."

    # Expo's splashscreen drawable references this named color. Some SDK 52
    # prebuild configurations emit the drawable without emitting colors.xml,
    # which makes AAPT resource linking fail. Preserve other generated colors.
    $valuesDirectory = Join-Path $MobileRoot "android\app\src\main\res\values"
    Ensure-Directory $valuesDirectory
    $colorsFile = Join-Path $valuesDirectory "colors.xml"
    if (Test-Path -LiteralPath $colorsFile -PathType Leaf) {
        $colorsXml = Get-Content -LiteralPath $colorsFile -Raw
        if ($colorsXml -notmatch 'name\s*=\s*"splashscreen_background"') {
            if ($colorsXml -notmatch '(?s)</resources>') {
                throw "Generated Android colors.xml has no resources closing element: $colorsFile"
            }
            $colorsXml = [regex]::Replace(
                $colorsXml,
                '(?s)</resources>',
                '    <color name="splashscreen_background">#0E1612</color>' + [Environment]::NewLine + '</resources>',
                1
            )
            Set-Content -LiteralPath $colorsFile -Value $colorsXml -Encoding UTF8
        }
    } else {
        @'
<resources>
    <color name="splashscreen_background">#0E1612</color>
</resources>
'@ | Set-Content -LiteralPath $colorsFile -Encoding UTF8
    }
    Write-Step "Generated the missing splash-screen background color resource."

    if (-not $UseDebugSigning) {
    Write-Step "Configuring release signing for the Android build."
    $gradleFile = Join-Path $MobileRoot "android\\app\\build.gradle"
    if (-not (Test-Path $gradleFile)) { throw "Missing generated Gradle file: $gradleFile" }
    $gradle = Get-Content -Raw $gradleFile

    if ($gradle -notmatch "FUTURE_FUNSPOT_RELEASE_SIGNING") {
        $signingBlock = @'

    // FUTURE_FUNSPOT_RELEASE_SIGNING: credentials are read from process environment only.
    signingConfigs {
        release {
            storeFile file(System.getenv("FUTURE_ANDROID_KEYSTORE"))
            storePassword System.getenv("FUTURE_ANDROID_KEYSTORE_PASSWORD")
            keyAlias System.getenv("FUTURE_ANDROID_KEY_ALIAS")
            keyPassword System.getenv("FUTURE_ANDROID_KEY_PASSWORD")
        }
    }
'@
        if ($gradle -notmatch "(?m)^\s*buildTypes\s*\{") { throw "Could not locate Gradle buildTypes block; refusing unsafe edit." }
        $gradle = [regex]::Replace($gradle, "(?m)^(\s*)buildTypes\s*\{", ($signingBlock + [Environment]::NewLine + '$1buildTypes {'), 1)
    }

    $releasePattern = "(?s)(buildTypes\s*\{.*?\brelease\s*\{.*?)(signingConfig\s+signingConfigs\.(?:debug|release))"
    if ([regex]::IsMatch($gradle, $releasePattern)) {
        $gradle = [regex]::Replace($gradle, $releasePattern, '$1signingConfig signingConfigs.release', 1)
    } else {
        $releaseOpen = "(?s)(buildTypes\s*\{.*?\brelease\s*\{)"
        if (-not [regex]::IsMatch($gradle, $releaseOpen)) { throw "Could not locate release buildType in Gradle file." }
        $gradle = [regex]::Replace($gradle, $releaseOpen, ('$1' + [Environment]::NewLine + '            signingConfig signingConfigs.release'), 1)
    }
    Set-Content -LiteralPath $gradleFile -Value $gradle -NoNewline
    }

    Push-Location (Join-Path $MobileRoot "android")
    try {
        if ($Artifact -in @("apk", "both")) {
            if ($UseDebugSigning) {
                Write-Step "Building installable debug-signed APK with Gradle."
                .\\gradlew.bat --no-daemon :app:assembleDebug --console=plain
            } else {
                Write-Step "Building upload-key-signed release APK with Gradle."
                .\\gradlew.bat --no-daemon :app:assembleRelease --console=plain
            }
            if ($LASTEXITCODE -ne 0) { throw "APK build failed: $LASTEXITCODE" }
        }
        if ($Artifact -in @("aab", "both")) {
            Write-Step "Building signed release AAB with Gradle."
            .\\gradlew.bat --no-daemon :app:bundleRelease --console=plain
            if ($LASTEXITCODE -ne 0) { throw "AAB build failed: $LASTEXITCODE" }
        }
        Write-Step "Verifying generated release artifacts."
        if ($Artifact -in @("apk", "both")) {
            if ($UseDebugSigning) {
                $apk = Join-Path (Get-Location) "app\\build\\outputs\\apk\\debug\\app-debug.apk"
            } else {
                $apk = Join-Path (Get-Location) "app\\build\\outputs\\apk\\release\\app-release.apk"
            }
            if (-not (Test-Path $apk)) { throw "APK output missing: $apk" }
            Write-Host "Built: $apk" -ForegroundColor Green
            if ($UseDebugSigning) {
                Write-Host "APK is installable for testing; it is not signed with the Funspot upload key." -ForegroundColor Yellow
            }
        }
        if ($Artifact -in @("aab", "both")) {
            $aab = Join-Path (Get-Location) "app\\build\\outputs\\bundle\\release\\app-release.aab"
            if (-not (Test-Path $aab)) { throw "AAB output missing: $aab" }
            Write-Host "Built: $aab" -ForegroundColor Green
        }
    } finally { Pop-Location }
} finally {
    Write-Step "Clearing signing secrets from the process environment."
    Remove-Item Env:FUTURE_ANDROID_KEYSTORE_PASSWORD -ErrorAction SilentlyContinue
    Remove-Item Env:FUTURE_ANDROID_KEY_PASSWORD -ErrorAction SilentlyContinue
    Pop-Location
}
)) {
        $reactGradle = [regex]::Replace(
            $reactGradle,
            '(?m)^\s*react\s*\{',
            { param($m) $m.Value + [Environment]::NewLine + '    root = new File(projectRoot)' },
            1
        )
    }
    if (-not [regex]::IsMatch($reactGradle, '(?m)^\s*root\s*=\s*new File\(projectRoot\)\s*
    Set-Content -LiteralPath $reactGradleFile -Value $reactGradle -NoNewline
    Write-Step "Pinned React Native and Metro project root to $MobileRoot."
    # Expo prebuild can leave launcher assets in both PNG and WebP formats
    # when a native project is reused with -SkipPrebuild. Android resource
    # merging treats equal resource names across extensions as duplicates.
    # app.json points at a PNG source, so retain PNG launchers and remove only
    # same-name WebP duplicates from generated mipmap density directories.
    $mipmapRoot = Join-Path $MobileRoot "android\\app\\src\\main\\res"
    if (Test-Path -LiteralPath $mipmapRoot -PathType Container) {
        $removedLauncherDuplicates = 0
        Get-ChildItem -LiteralPath $mipmapRoot -Directory -Filter "mipmap-*" | ForEach-Object {
            $densityDirectory = $_.FullName
            Get-ChildItem -LiteralPath $densityDirectory -File -Filter "ic_launcher*.webp" | ForEach-Object {
                $pngCounterpart = [System.IO.Path]::ChangeExtension($_.FullName, ".png")
                if (Test-Path -LiteralPath $pngCounterpart -PathType Leaf) {
                    Remove-Item -LiteralPath $_.FullName -Force
                    $removedLauncherDuplicates++
                }
            }
        }
        if ($removedLauncherDuplicates -gt 0) {
            Write-Step "Removed $removedLauncherDuplicates stale WebP launcher duplicates; keeping the configured PNG icons."
        }
    }

    # Gradle does not reliably inherit Android Studio SDK discovery on Windows.
    # Persist the SDK path in the generated project for every Gradle invocation.
    $sdkPathForGradle = $env:ANDROID_HOME.Replace("\", "/")
    Set-Content -LiteralPath (Join-Path $MobileRoot "android\local.properties") -Value "sdk.dir=$sdkPathForGradle" -Encoding ASCII
    Write-Step "Configured Android SDK at $env:ANDROID_HOME."

    # React Native 0.76 and Expo SDK 52 use AndroidX dependencies. Running
    # Jetifier against react-android's large AAR needlessly duplicates the
    # transform and was exhausting the default Gradle heap on Windows.
    # Persist conservative, D-drive-friendly Gradle settings after prebuild.
    $gradlePropertiesPath = Join-Path $MobileRoot "android\\gradle.properties"
    $gradleProperties = if (Test-Path -LiteralPath $gradlePropertiesPath) {
        @(Get-Content -LiteralPath $gradlePropertiesPath)
    } else { @() }
    $requiredGradleProperties = [ordered]@{
        "org.gradle.jvmargs" = "-Xmx3g -XX:MaxMetaspaceSize=1g -Dfile.encoding=UTF-8"
        "org.gradle.workers.max" = "2"
        "org.gradle.parallel" = "false"
        "android.useAndroidX" = "true"
        "android.enableJetifier" = "false"
        # Expo/RN read this Gradle property when generating the app module's
        # defaultConfig. app.json alone can be overridden by the template.
        "android.minSdkVersion" = "24"
    }
    foreach ($property in $requiredGradleProperties.GetEnumerator()) {
        $pattern = "^\\s*" + [regex]::Escape($property.Key) + "\\s*="
        $matchingLine = -1
        for ($i = 0; $i -lt $gradleProperties.Count; $i++) {
            if ($gradleProperties[$i] -match $pattern) { $matchingLine = $i; break }
        }
        $line = "$($property.Key)=$($property.Value)"
        if ($matchingLine -ge 0) { $gradleProperties[$matchingLine] = $line }
        else { $gradleProperties += $line }
    }
    Set-Content -LiteralPath $gradlePropertiesPath -Value $gradleProperties -Encoding ASCII
    Write-Step "Configured Gradle heap, worker limits, AndroidX, minSdkVersion 24 and disabled redundant Jetifier transforms."

    # Expo SDK 52 resolves Kotlin 1.9.25. expo-modules-core enables Compose,
    # so pin its compiler extension to the matching 1.5.15 release.
    $expoCoreGradle = Join-Path $MobileRoot "node_modules\expo-modules-core\android\build.gradle"
    if (-not (Test-Path -LiteralPath $expoCoreGradle -PathType Leaf)) {
        throw "Missing expo-modules-core Android Gradle file: $expoCoreGradle"
    }
    $expoCoreBuild = Get-Content -LiteralPath $expoCoreGradle -Raw
    if ($expoCoreBuild -match "(?s)composeOptions\s*\{") {
        $expoCoreBuild = [regex]::Replace(
            $expoCoreBuild,
            "(?s)composeOptions\s*\{[^}]*\}",
            'composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }',
            1
        )
    } elseif ($expoCoreBuild -match "(?s)(buildFeatures\s*\{[^}]*compose\s+true[^}]*\})") {
        $expoCoreBuild = [regex]::Replace(
            $expoCoreBuild,
            "(?s)(buildFeatures\s*\{[^}]*compose\s+true[^}]*\})",
            '$1' + [Environment]::NewLine + '    composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }',
            1
        )
    } else {
        throw "Could not locate Compose-enabled buildFeatures in expo-modules-core; refusing to suppress Kotlin compatibility checks."
    }
    Set-Content -LiteralPath $expoCoreGradle -Value $expoCoreBuild -NoNewline
    Write-Step "Aligned expo-modules-core Compose Compiler 1.5.15 with Kotlin 1.9.25."

    # Expo's generated adaptive icon references this drawable even when the
    # app config supplies only a backgroundColor. Recreate it after every prebuild.
    $launcherDrawableDirectory = Join-Path $MobileRoot "android\app\src\main\res\drawable"
    Ensure-Directory $launcherDrawableDirectory
    $launcherBackground = Join-Path $launcherDrawableDirectory "ic_launcher_background.xml"
    @'
<shape xmlns:android="http://schemas.android.com/apk/res/android" android:shape="rectangle">
    <solid android:color="#0E1612" />
</shape>
'@ | Set-Content -LiteralPath $launcherBackground -Encoding UTF8
    Write-Step "Generated the missing adaptive launcher background drawable."

    # Expo's splashscreen drawable references this named color. Some SDK 52
    # prebuild configurations emit the drawable without emitting colors.xml,
    # which makes AAPT resource linking fail. Preserve other generated colors.
    $valuesDirectory = Join-Path $MobileRoot "android\app\src\main\res\values"
    Ensure-Directory $valuesDirectory
    $colorsFile = Join-Path $valuesDirectory "colors.xml"
    if (Test-Path -LiteralPath $colorsFile -PathType Leaf) {
        $colorsXml = Get-Content -LiteralPath $colorsFile -Raw
        if ($colorsXml -notmatch 'name\s*=\s*"splashscreen_background"') {
            if ($colorsXml -notmatch '(?s)</resources>') {
                throw "Generated Android colors.xml has no resources closing element: $colorsFile"
            }
            $colorsXml = [regex]::Replace(
                $colorsXml,
                '(?s)</resources>',
                '    <color name="splashscreen_background">#0E1612</color>' + [Environment]::NewLine + '</resources>',
                1
            )
            Set-Content -LiteralPath $colorsFile -Value $colorsXml -Encoding UTF8
        }
    } else {
        @'
<resources>
    <color name="splashscreen_background">#0E1612</color>
</resources>
'@ | Set-Content -LiteralPath $colorsFile -Encoding UTF8
    }
    Write-Step "Generated the missing splash-screen background color resource."

    if (-not $UseDebugSigning) {
    Write-Step "Configuring release signing for the Android build."
    $gradleFile = Join-Path $MobileRoot "android\\app\\build.gradle"
    if (-not (Test-Path $gradleFile)) { throw "Missing generated Gradle file: $gradleFile" }
    $gradle = Get-Content -Raw $gradleFile

    if ($gradle -notmatch "FUTURE_FUNSPOT_RELEASE_SIGNING") {
        $signingBlock = @'

    // FUTURE_FUNSPOT_RELEASE_SIGNING: credentials are read from process environment only.
    signingConfigs {
        release {
            storeFile file(System.getenv("FUTURE_ANDROID_KEYSTORE"))
            storePassword System.getenv("FUTURE_ANDROID_KEYSTORE_PASSWORD")
            keyAlias System.getenv("FUTURE_ANDROID_KEY_ALIAS")
            keyPassword System.getenv("FUTURE_ANDROID_KEY_PASSWORD")
        }
    }
'@
        if ($gradle -notmatch "(?m)^\s*buildTypes\s*\{") { throw "Could not locate Gradle buildTypes block; refusing unsafe edit." }
        $gradle = [regex]::Replace($gradle, "(?m)^(\s*)buildTypes\s*\{", ($signingBlock + [Environment]::NewLine + '$1buildTypes {'), 1)
    }

    $releasePattern = "(?s)(buildTypes\s*\{.*?\brelease\s*\{.*?)(signingConfig\s+signingConfigs\.(?:debug|release))"
    if ([regex]::IsMatch($gradle, $releasePattern)) {
        $gradle = [regex]::Replace($gradle, $releasePattern, '$1signingConfig signingConfigs.release', 1)
    } else {
        $releaseOpen = "(?s)(buildTypes\s*\{.*?\brelease\s*\{)"
        if (-not [regex]::IsMatch($gradle, $releaseOpen)) { throw "Could not locate release buildType in Gradle file." }
        $gradle = [regex]::Replace($gradle, $releaseOpen, ('$1' + [Environment]::NewLine + '            signingConfig signingConfigs.release'), 1)
    }
    Set-Content -LiteralPath $gradleFile -Value $gradle -NoNewline
    }

    Push-Location (Join-Path $MobileRoot "android")
    try {
        if ($Artifact -in @("apk", "both")) {
            if ($UseDebugSigning) {
                Write-Step "Building installable debug-signed APK with Gradle."
                .\\gradlew.bat --no-daemon :app:assembleDebug --console=plain
            } else {
                Write-Step "Building upload-key-signed release APK with Gradle."
                .\\gradlew.bat --no-daemon :app:assembleRelease --console=plain
            }
            if ($LASTEXITCODE -ne 0) { throw "APK build failed: $LASTEXITCODE" }
        }
        if ($Artifact -in @("aab", "both")) {
            Write-Step "Building signed release AAB with Gradle."
            .\\gradlew.bat --no-daemon :app:bundleRelease --console=plain
            if ($LASTEXITCODE -ne 0) { throw "AAB build failed: $LASTEXITCODE" }
        }
        Write-Step "Verifying generated release artifacts."
        if ($Artifact -in @("apk", "both")) {
            if ($UseDebugSigning) {
                $apk = Join-Path (Get-Location) "app\\build\\outputs\\apk\\debug\\app-debug.apk"
            } else {
                $apk = Join-Path (Get-Location) "app\\build\\outputs\\apk\\release\\app-release.apk"
            }
            if (-not (Test-Path $apk)) { throw "APK output missing: $apk" }
            Write-Host "Built: $apk" -ForegroundColor Green
            if ($UseDebugSigning) {
                Write-Host "APK is installable for testing; it is not signed with the Funspot upload key." -ForegroundColor Yellow
            }
        }
        if ($Artifact -in @("aab", "both")) {
            $aab = Join-Path (Get-Location) "app\\build\\outputs\\bundle\\release\\app-release.aab"
            if (-not (Test-Path $aab)) { throw "AAB output missing: $aab" }
            Write-Host "Built: $aab" -ForegroundColor Green
        }
    } finally { Pop-Location }
} finally {
    Write-Step "Clearing signing secrets from the process environment."
    Remove-Item Env:FUTURE_ANDROID_KEYSTORE_PASSWORD -ErrorAction SilentlyContinue
    Remove-Item Env:FUTURE_ANDROID_KEY_PASSWORD -ErrorAction SilentlyContinue
    Pop-Location
}
)) {
        throw "Failed to pin React Native Gradle root to the absolute mobile app directory."
    }
    Set-Content -LiteralPath $reactGradleFile -Value $reactGradle -NoNewline
    Write-Step "Pinned React Native and Metro project root to $MobileRoot."
    # Expo prebuild can leave launcher assets in both PNG and WebP formats
    # when a native project is reused with -SkipPrebuild. Android resource
    # merging treats equal resource names across extensions as duplicates.
    # app.json points at a PNG source, so retain PNG launchers and remove only
    # same-name WebP duplicates from generated mipmap density directories.
    $mipmapRoot = Join-Path $MobileRoot "android\\app\\src\\main\\res"
    if (Test-Path -LiteralPath $mipmapRoot -PathType Container) {
        $removedLauncherDuplicates = 0
        Get-ChildItem -LiteralPath $mipmapRoot -Directory -Filter "mipmap-*" | ForEach-Object {
            $densityDirectory = $_.FullName
            Get-ChildItem -LiteralPath $densityDirectory -File -Filter "ic_launcher*.webp" | ForEach-Object {
                $pngCounterpart = [System.IO.Path]::ChangeExtension($_.FullName, ".png")
                if (Test-Path -LiteralPath $pngCounterpart -PathType Leaf) {
                    Remove-Item -LiteralPath $_.FullName -Force
                    $removedLauncherDuplicates++
                }
            }
        }
        if ($removedLauncherDuplicates -gt 0) {
            Write-Step "Removed $removedLauncherDuplicates stale WebP launcher duplicates; keeping the configured PNG icons."
        }
    }

    # Gradle does not reliably inherit Android Studio SDK discovery on Windows.
    # Persist the SDK path in the generated project for every Gradle invocation.
    $sdkPathForGradle = $env:ANDROID_HOME.Replace("\", "/")
    Set-Content -LiteralPath (Join-Path $MobileRoot "android\local.properties") -Value "sdk.dir=$sdkPathForGradle" -Encoding ASCII
    Write-Step "Configured Android SDK at $env:ANDROID_HOME."

    # React Native 0.76 and Expo SDK 52 use AndroidX dependencies. Running
    # Jetifier against react-android's large AAR needlessly duplicates the
    # transform and was exhausting the default Gradle heap on Windows.
    # Persist conservative, D-drive-friendly Gradle settings after prebuild.
    $gradlePropertiesPath = Join-Path $MobileRoot "android\\gradle.properties"
    $gradleProperties = if (Test-Path -LiteralPath $gradlePropertiesPath) {
        @(Get-Content -LiteralPath $gradlePropertiesPath)
    } else { @() }
    $requiredGradleProperties = [ordered]@{
        "org.gradle.jvmargs" = "-Xmx3g -XX:MaxMetaspaceSize=1g -Dfile.encoding=UTF-8"
        "org.gradle.workers.max" = "2"
        "org.gradle.parallel" = "false"
        "android.useAndroidX" = "true"
        "android.enableJetifier" = "false"
        # Expo/RN read this Gradle property when generating the app module's
        # defaultConfig. app.json alone can be overridden by the template.
        "android.minSdkVersion" = "24"
    }
    foreach ($property in $requiredGradleProperties.GetEnumerator()) {
        $pattern = "^\\s*" + [regex]::Escape($property.Key) + "\\s*="
        $matchingLine = -1
        for ($i = 0; $i -lt $gradleProperties.Count; $i++) {
            if ($gradleProperties[$i] -match $pattern) { $matchingLine = $i; break }
        }
        $line = "$($property.Key)=$($property.Value)"
        if ($matchingLine -ge 0) { $gradleProperties[$matchingLine] = $line }
        else { $gradleProperties += $line }
    }
    Set-Content -LiteralPath $gradlePropertiesPath -Value $gradleProperties -Encoding ASCII
    Write-Step "Configured Gradle heap, worker limits, AndroidX, minSdkVersion 24 and disabled redundant Jetifier transforms."

    # Expo SDK 52 resolves Kotlin 1.9.25. expo-modules-core enables Compose,
    # so pin its compiler extension to the matching 1.5.15 release.
    $expoCoreGradle = Join-Path $MobileRoot "node_modules\expo-modules-core\android\build.gradle"
    if (-not (Test-Path -LiteralPath $expoCoreGradle -PathType Leaf)) {
        throw "Missing expo-modules-core Android Gradle file: $expoCoreGradle"
    }
    $expoCoreBuild = Get-Content -LiteralPath $expoCoreGradle -Raw
    if ($expoCoreBuild -match "(?s)composeOptions\s*\{") {
        $expoCoreBuild = [regex]::Replace(
            $expoCoreBuild,
            "(?s)composeOptions\s*\{[^}]*\}",
            'composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }',
            1
        )
    } elseif ($expoCoreBuild -match "(?s)(buildFeatures\s*\{[^}]*compose\s+true[^}]*\})") {
        $expoCoreBuild = [regex]::Replace(
            $expoCoreBuild,
            "(?s)(buildFeatures\s*\{[^}]*compose\s+true[^}]*\})",
            '$1' + [Environment]::NewLine + '    composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }',
            1
        )
    } else {
        throw "Could not locate Compose-enabled buildFeatures in expo-modules-core; refusing to suppress Kotlin compatibility checks."
    }
    Set-Content -LiteralPath $expoCoreGradle -Value $expoCoreBuild -NoNewline
    Write-Step "Aligned expo-modules-core Compose Compiler 1.5.15 with Kotlin 1.9.25."

    # Expo's generated adaptive icon references this drawable even when the
    # app config supplies only a backgroundColor. Recreate it after every prebuild.
    $launcherDrawableDirectory = Join-Path $MobileRoot "android\app\src\main\res\drawable"
    Ensure-Directory $launcherDrawableDirectory
    $launcherBackground = Join-Path $launcherDrawableDirectory "ic_launcher_background.xml"
    @'
<shape xmlns:android="http://schemas.android.com/apk/res/android" android:shape="rectangle">
    <solid android:color="#0E1612" />
</shape>
'@ | Set-Content -LiteralPath $launcherBackground -Encoding UTF8
    Write-Step "Generated the missing adaptive launcher background drawable."

    # Expo's splashscreen drawable references this named color. Some SDK 52
    # prebuild configurations emit the drawable without emitting colors.xml,
    # which makes AAPT resource linking fail. Preserve other generated colors.
    $valuesDirectory = Join-Path $MobileRoot "android\app\src\main\res\values"
    Ensure-Directory $valuesDirectory
    $colorsFile = Join-Path $valuesDirectory "colors.xml"
    if (Test-Path -LiteralPath $colorsFile -PathType Leaf) {
        $colorsXml = Get-Content -LiteralPath $colorsFile -Raw
        if ($colorsXml -notmatch 'name\s*=\s*"splashscreen_background"') {
            if ($colorsXml -notmatch '(?s)</resources>') {
                throw "Generated Android colors.xml has no resources closing element: $colorsFile"
            }
            $colorsXml = [regex]::Replace(
                $colorsXml,
                '(?s)</resources>',
                '    <color name="splashscreen_background">#0E1612</color>' + [Environment]::NewLine + '</resources>',
                1
            )
            Set-Content -LiteralPath $colorsFile -Value $colorsXml -Encoding UTF8
        }
    } else {
        @'
<resources>
    <color name="splashscreen_background">#0E1612</color>
</resources>
'@ | Set-Content -LiteralPath $colorsFile -Encoding UTF8
    }
    Write-Step "Generated the missing splash-screen background color resource."

    if (-not $UseDebugSigning) {
    Write-Step "Configuring release signing for the Android build."
    $gradleFile = Join-Path $MobileRoot "android\\app\\build.gradle"
    if (-not (Test-Path $gradleFile)) { throw "Missing generated Gradle file: $gradleFile" }
    $gradle = Get-Content -Raw $gradleFile

    if ($gradle -notmatch "FUTURE_FUNSPOT_RELEASE_SIGNING") {
        $signingBlock = @'

    // FUTURE_FUNSPOT_RELEASE_SIGNING: credentials are read from process environment only.
    signingConfigs {
        release {
            storeFile file(System.getenv("FUTURE_ANDROID_KEYSTORE"))
            storePassword System.getenv("FUTURE_ANDROID_KEYSTORE_PASSWORD")
            keyAlias System.getenv("FUTURE_ANDROID_KEY_ALIAS")
            keyPassword System.getenv("FUTURE_ANDROID_KEY_PASSWORD")
        }
    }
'@
        if ($gradle -notmatch "(?m)^\s*buildTypes\s*\{") { throw "Could not locate Gradle buildTypes block; refusing unsafe edit." }
        $gradle = [regex]::Replace($gradle, "(?m)^(\s*)buildTypes\s*\{", ($signingBlock + [Environment]::NewLine + '$1buildTypes {'), 1)
    }

    $releasePattern = "(?s)(buildTypes\s*\{.*?\brelease\s*\{.*?)(signingConfig\s+signingConfigs\.(?:debug|release))"
    if ([regex]::IsMatch($gradle, $releasePattern)) {
        $gradle = [regex]::Replace($gradle, $releasePattern, '$1signingConfig signingConfigs.release', 1)
    } else {
        $releaseOpen = "(?s)(buildTypes\s*\{.*?\brelease\s*\{)"
        if (-not [regex]::IsMatch($gradle, $releaseOpen)) { throw "Could not locate release buildType in Gradle file." }
        $gradle = [regex]::Replace($gradle, $releaseOpen, ('$1' + [Environment]::NewLine + '            signingConfig signingConfigs.release'), 1)
    }
    Set-Content -LiteralPath $gradleFile -Value $gradle -NoNewline
    }

    Push-Location (Join-Path $MobileRoot "android")
    try {
        if ($Artifact -in @("apk", "both")) {
            if ($UseDebugSigning) {
                Write-Step "Building installable debug-signed APK with Gradle."
                .\\gradlew.bat --no-daemon :app:assembleDebug --console=plain
            } else {
                Write-Step "Building upload-key-signed release APK with Gradle."
                .\\gradlew.bat --no-daemon :app:assembleRelease --console=plain
            }
            if ($LASTEXITCODE -ne 0) { throw "APK build failed: $LASTEXITCODE" }
        }
        if ($Artifact -in @("aab", "both")) {
            Write-Step "Building signed release AAB with Gradle."
            .\\gradlew.bat --no-daemon :app:bundleRelease --console=plain
            if ($LASTEXITCODE -ne 0) { throw "AAB build failed: $LASTEXITCODE" }
        }
        Write-Step "Verifying generated release artifacts."
        if ($Artifact -in @("apk", "both")) {
            if ($UseDebugSigning) {
                $apk = Join-Path (Get-Location) "app\\build\\outputs\\apk\\debug\\app-debug.apk"
            } else {
                $apk = Join-Path (Get-Location) "app\\build\\outputs\\apk\\release\\app-release.apk"
            }
            if (-not (Test-Path $apk)) { throw "APK output missing: $apk" }
            Write-Host "Built: $apk" -ForegroundColor Green
            if ($UseDebugSigning) {
                Write-Host "APK is installable for testing; it is not signed with the Funspot upload key." -ForegroundColor Yellow
            }
        }
        if ($Artifact -in @("aab", "both")) {
            $aab = Join-Path (Get-Location) "app\\build\\outputs\\bundle\\release\\app-release.aab"
            if (-not (Test-Path $aab)) { throw "AAB output missing: $aab" }
            Write-Host "Built: $aab" -ForegroundColor Green
        }
    } finally { Pop-Location }
} finally {
    Write-Step "Clearing signing secrets from the process environment."
    Remove-Item Env:FUTURE_ANDROID_KEYSTORE_PASSWORD -ErrorAction SilentlyContinue
    Remove-Item Env:FUTURE_ANDROID_KEY_PASSWORD -ErrorAction SilentlyContinue
    Pop-Location
}
