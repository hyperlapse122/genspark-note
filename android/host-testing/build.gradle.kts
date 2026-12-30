plugins {
    id("org.jetbrains.kotlin.jvm")
    id("maven-publish")
    `java-library`
}

val generated = rootProject.layout.projectDirectory.dir("../target/dist/host")
val os = System.getProperty("os.name").lowercase()
val platform = if (os.startsWith("mac")) "darwin" else "linux"
val architecture = when (val machine = System.getProperty("os.arch")) {
    "arm64", "aarch64" -> "aarch64"
    "amd64", "x86_64" -> "x86-64"
    else -> machine
}
val nativeLibraries = listOf("sdk", "testing", "host").map {
    generated.file("libnote_$it." + if (platform == "darwin") "dylib" else "so").asFile
}
kotlin {
    compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) }
    sourceSets["main"].kotlin.srcDirs(
        generated.dir("kotlin"),
        rootProject.layout.projectDirectory.dir("testing/src/main/kotlin"),
    )
}
java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
    withSourcesJar()
}
dependencies {
    implementation("net.java.dev.jna:jna:5.18.1")
}

val verifyBindings by tasks.registering {
    doLast {
        check(nativeLibraries.all { it.isFile }) { "Generate the host bindings with tools/bindings.py first." }
    }
}
tasks.named("compileKotlin") { dependsOn(verifyBindings) }
tasks.processResources {
    dependsOn(verifyBindings)
    from(nativeLibraries) { into("$platform-$architecture") }
}

publishing {
    publications.register<MavenPublication>("release") {
        from(components["java"])
        groupId = "dev.h82.note"
        artifactId = "note-host-testing"
        version = rootProject.extra["noteVersion"] as String
    }
    repositories { maven { url = uri(rootProject.layout.buildDirectory.dir("maven")) } }
}
