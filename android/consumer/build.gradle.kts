plugins {
    id("com.android.application") version "8.13.2"
    id("org.jetbrains.kotlin.android") version "2.2.20"
}
android {
    namespace = "dev.h82.note.consumer"
    compileSdk = 36
    buildToolsVersion = "36.0.0"
    defaultConfig {
        applicationId = "dev.h82.note.consumer"
        minSdk = 29
        targetSdk = 36
        providers.gradleProperty("noteAbi").orNull?.let { ndk.abiFilters.add(it) }
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

val noteVersion = providers.gradleProperty("noteVersion").orElse("0.3.0").get()
dependencies {
    implementation("dev.h82.note:note-sdk:$noteVersion")
    debugImplementation("dev.h82.note:note-testing:$noteVersion")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
}
