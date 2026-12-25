plugins {
    alias(libs.plugins.android.library)
}

android {
    namespace = "com.wavelink.core.discovery"
    compileSdk = 35

    defaultConfig {
        minSdk = 29
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }
}

dependencies {
    api(project(":core:protocol"))
    api(libs.kotlinx.coroutines.android)
    testImplementation(libs.junit)
}
