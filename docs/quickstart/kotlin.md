# Kotlin quickstart

Build an Android app that records with a simulated Note, imports the recording, and verifies it. The app works offline. It needs no credentials and no recorder.

> [!IMPORTANT]
> These steps need a published release. If `v0.3.0` is not on the [releases page](https://github.com/hyperlapse122/genspark-note/releases), [build from source](../build.md) instead.

## Prerequisites

- JDK 17 or 21. Gradle 8.13 does not run on JDK 24 or later.
- Android SDK Platform 36 and Build Tools 36.0.0, with `ANDROID_HOME` set to the SDK directory and `adb` on your `PATH`.
- [Gradle](https://gradle.org/install/), to create the project wrapper.
- An Android device with USB debugging or a running Android emulator, with Android 10 (API 29) or later.
- A GitHub account.

You do not need the Android NDK or Rust.

## Store a GitHub token

GitHub Packages asks for a token even when the package is public.

1. Create a [classic personal access token](https://github.com/settings/tokens/new?scopes=read:packages) with only the `read:packages` scope. GitHub Packages does not accept fine-grained tokens.
2. Add your GitHub username and the token to `~/.gradle/gradle.properties`. This file is outside the project, so Git cannot commit it.

```properties
notePackagesUsername=YOUR_GITHUB_USERNAME
notePackagesPassword=YOUR_TOKEN
```

On a CI server, set the environment variables `ORG_GRADLE_PROJECT_notePackagesUsername` and `ORG_GRADLE_PROJECT_notePackagesPassword` instead.

## Create the project

<!-- run -->
```sh
mkdir note-quickstart
cd note-quickstart
touch settings.gradle.kts
gradle wrapper --gradle-version 8.13
```

Replace `settings.gradle.kts` with this file. Gradle reads the two properties because their prefix matches the repository name, `notePackages`.

<!-- file: settings.gradle.kts -->
```kotlin
import org.gradle.authentication.http.BasicAuthentication

pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
        maven {
            name = "notePackages"
            url = uri("https://maven.pkg.github.com/hyperlapse122/genspark-note")
            credentials(PasswordCredentials::class)
            authentication { create<BasicAuthentication>("basic") }
            content { includeGroup("dev.h82.note") }
        }
    }
}
rootProject.name = "note-quickstart"
include(":app")
```

Create `gradle.properties`.

<!-- file: gradle.properties -->
```properties
android.useAndroidX=true
```

Create `app/build.gradle.kts`.

<!-- file: app/build.gradle.kts -->
```kotlin
plugins {
    id("com.android.application") version "8.13.2"
    id("org.jetbrains.kotlin.android") version "2.2.20"
}

android {
    namespace = "com.example.notequickstart"
    compileSdk = 36
    buildToolsVersion = "36.0.0"
    defaultConfig {
        applicationId = "com.example.notequickstart"
        minSdk = 29
        targetSdk = 36
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    implementation("dev.h82.note:note-sdk:0.3.0")
    // The simulated recorder. Remove it from an app that you ship.
    implementation("dev.h82.note:note-testing:0.3.0")
}
```

Create `app/src/main/AndroidManifest.xml`.

<!-- file: app/src/main/AndroidManifest.xml -->
```xml
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <application android:label="Note Quickstart">
        <activity android:name=".MainActivity" android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>
```

Create `app/src/main/kotlin/com/example/notequickstart/MainActivity.kt`.

<!-- file: app/src/main/kotlin/com/example/notequickstart/MainActivity.kt -->
```kotlin
package com.example.notequickstart

import android.app.Activity
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.widget.TextView
import dev.h82.note.Session
import dev.h82.note.testing.BridgeTransport
import dev.h82.note.testing.TestKeys
import kotlin.concurrent.thread

class MainActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val text = TextView(this).apply { gravity = Gravity.CENTER }
        setContentView(text)
        thread {
            val message = "Note SDK loaded. Verified recordings: ${verifyImport()}"
            Log.i("NoteQuickstart", message)
            runOnUiThread { text.text = message }
        }
    }

    // The address mock://local starts a private simulated recorder inside the app.
    private fun verifyImport(): Int = BridgeTransport("mock://local", "").use { transport ->
        val directory = filesDir.resolve("recordings").apply { mkdirs() }
        Session(transport, "quickstart", directory.absolutePath, TestKeys.APP_KEY, TestKeys.AUTH_KEY_HEX).use { session ->
            val note = session.scan(500u).first()
            session.connect(note, !note.bound)
            session.start(1u)
            session.stop()
            val verified = session.inventory().files.count { session.download(it, false).verified }
            session.disconnect()
            verified
        }
    }
}
```

## Run it

Connect the device or start the emulator, then install and open the app:

<!-- run -->
```sh
./gradlew installDebug
adb shell am start -n com.example.notequickstart/.MainActivity
adb logcat -m 1 -s NoteQuickstart:I
```

The app shows this text, and the last command prints it after the time and the log tag:

<!-- output -->
```text
Note SDK loaded. Verified recordings: 1
```

If Gradle reports `401 Unauthorized`, check the token scope and the two property names. You can also open the `note-quickstart` directory in Android Studio and run the `app` configuration.

To update the SDK, change the version in `app/build.gradle.kts` to a [published release](https://github.com/hyperlapse122/genspark-note/releases).

## Choose the right package

| Package | Use it for |
| --- | --- |
| `dev.h82.note:note-sdk:0.3.0` | Your app. This AAR is the production SDK and supports `arm64-v8a`, `armeabi-v7a`, `x86`, and `x86_64`. |
| `dev.h82.note:note-testing:0.3.0` | Android tests and simulation modes that run against a simulated recorder. Do not ship this AAR in your app. |
| `dev.h82.note:note-host-testing:0.3.0` | JVM tests that start a simulated recorder on your computer. The published JAR runs on Apple silicon Macs only. |

## Know the limits of the Kotlin API

- The production SDK runs on Android only. There is no JVM desktop or Kotlin Multiplatform artifact.
- `Session` methods block and are not `suspend` functions. Call them on `Dispatchers.IO` or a worker thread.
- There is no `Flow` for recorder events. Call `poll()` and `nextEvent()` repeatedly.
- The SDK does not store credentials. Encrypt them with a key in Android Keystore.

## Connect a recorder

You need a physical Note and the owner's credentials. Follow [Connect over Bluetooth](../../android/README.md#connect-over-bluetooth) for permissions, discovery, and the connection.
