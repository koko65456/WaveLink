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
        google()
        mavenCentral()
    }
}

rootProject.name = "WaveLink"

include(":app")
include(":core:protocol")
include(":core:security")
include(":core:storage")
include(":core:discovery")
include(":core:network")
include(":core:audio")
