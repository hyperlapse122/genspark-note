plugins {
    id("org.jetbrains.kotlin.jvm") version "2.2.20"
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}
kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

val noteVersion = providers.gradleProperty("noteVersion").orElse("0.3.0").get()
dependencies {
    testImplementation("dev.h82.note:note-host-testing:$noteVersion")
    testImplementation("junit:junit:4.13.2")
}
tasks.test { testLogging { events("passed", "failed", "skipped") } }
