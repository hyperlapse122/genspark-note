plugins {
    id("com.android.library") version "8.13.2" apply false
    id("com.android.application") version "8.13.2" apply false
    id("org.jetbrains.kotlin.android") version "2.2.20" apply false
    id("org.jetbrains.kotlin.jvm") version "2.2.20" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.20" apply false
}

val workspacePackage = file("../Cargo.toml").readText()
    .substringAfter("[workspace.package]").substringBefore("[")
extra["noteVersion"] = requireNotNull(Regex("""(?m)^version\s*=\s*"([^"]+)"""").find(workspacePackage)) {
    "The Cargo workspace must specify a package version."
}.groupValues[1]

subprojects {
    pluginManager.withPlugin("maven-publish") {
        tasks.withType<AbstractArchiveTask>().configureEach {
            isPreserveFileTimestamps = false
            isReproducibleFileOrder = true
        }
    }
}
