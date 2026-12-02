# Android release build (Windows)

Run in PowerShell from the repository root:

```powershell
powershell -ExecutionPolicy Bypass -File .\frontend\apps\mobile\scripts\build-android.ps1 -Artifact aab
```

Use `-Artifact apk` for an installable APK, `-Artifact both` for both outputs, or `-SkipClean` to retain generated project outputs.

## Signing

The script uses the original Funspot Android keystore. Place it in the Future repository root as `funspot-upload.jks`, or set `FUTURE_ANDROID_KEYSTORE` to its existing location. The default alias is `FunzyKey`; override it with `FUTURE_ANDROID_KEY_ALIAS` if the original key uses another alias. The password is prompted at build time and is never written to the repository or Gradle properties.

If the key is EAS-managed, export/download the original Android keystore from EAS first. A SHA fingerprint cannot recreate a private signing key. Never commit the keystore, passwords, signing properties, or Google service credentials.

## D-drive storage and cleanup

- Gradle downloads/cache: `D:\FutureBuild\gradle`
- npm cache: `D:\FutureBuild\npm`
- temporary files: `D:\FutureBuild\tmp`
- signing material: Future repository root (`funspot-upload.jks`)

A normal build removes generated Android build outputs, the project-local Gradle cache, Expo/Metro caches, and native CMake outputs. It preserves the D-drive Gradle dependency cache and every signing file. The repository-root keystore is never a cleanup target and is excluded from Git by `.gitignore`.

The Android application ID must be `com.tech.Funzy` while using the Funspot Firebase Android registration. Migrate to an Future-specific package only when the separate identity migration is planned.

## Requirements

Windows PowerShell, Node.js/npm, a JDK compatible with the project's Android Gradle Plugin, Android SDK/build-tools, and the original Funspot release keystore.
