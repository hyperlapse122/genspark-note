plugins {
    id("org.jetbrains.kotlin.jvm")
    id("maven-publish")
    `java-library`
}

val staged = rootProject.layout.projectDirectory.dir("../target/android")
kotlin {
    compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) }
    sourceSets["main"].kotlin.srcDirs(
        staged.dir("sdk/kotlin"),
        staged.dir("bridge/kotlin"),
        staged.dir("host/kotlin"),
        rootProject.layout.projectDirectory.dir("bridge/src/main/kotlin"),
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

val verifyNativeInputs by tasks.registering {
    doLast {
        check(staged.dir("host/resources").asFile.walkTopDown().count {
            it.extension in setOf("dylib", "so", "dll")
        } == 3) { "Build and stage the JVM native libraries with scripts/android.sh." }
    }
}
tasks.named("compileKotlin") { dependsOn(verifyNativeInputs) }
tasks.processResources {
    dependsOn(verifyNativeInputs)
    from(staged.dir("host/resources"))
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
