plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    id("maven-publish")
}

val generated = rootProject.layout.projectDirectory.dir("../target/android/bridge")
android {
    namespace = "dev.h82.note.bridge"
    compileSdk = 36
    buildToolsVersion = "36.0.0"
    defaultConfig {
        minSdk = 29
        consumerProguardFiles("consumer-rules.pro")
    }
    sourceSets["main"].java.srcDir(generated.dir("kotlin"))
    sourceSets["main"].jniLibs.srcDir(generated.dir("jniLibs"))
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    publishing { singleVariant("release") { withSourcesJar() } }
}
kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

dependencies {
    implementation("net.java.dev.jna:jna:5.18.1@aar")
    api(project(":sdk"))
}

val verifyNativeInputs by tasks.registering {
    doLast {
        check(generated.dir("kotlin").asFile.walkTopDown().any { it.extension == "kt" } &&
            generated.dir("jniLibs").asFile.walkTopDown().any { it.extension == "so" }) {
            "Build and stage the native inputs with scripts/android.sh."
        }
    }
}
tasks.named("preBuild") { dependsOn(verifyNativeInputs) }

afterEvaluate {
    publishing {
        publications.register<MavenPublication>("release") {
            from(components["release"])
            groupId = "dev.h82.note"
            artifactId = "note-bridge"
            version = rootProject.extra["noteVersion"] as String
        }
        repositories { maven { url = uri(rootProject.layout.buildDirectory.dir("maven")) } }
    }
}
