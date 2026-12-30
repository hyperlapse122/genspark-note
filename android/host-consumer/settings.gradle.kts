pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        maven {
            url = uri(providers.gradleProperty("noteRepository").getOrElse("../build/maven"))
            content { includeGroup("dev.h82.note") }
        }
        google()
        mavenCentral()
    }
}

rootProject.name = "note-host-consumer"
