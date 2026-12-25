plugins {
    alias(libs.plugins.android.library)
}

android {
    namespace = "com.wavelink.core.network"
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
    api(project(":core:security"))
    api(project(":core:storage"))
    api(libs.kotlinx.coroutines.android)
    testImplementation(libs.junit)
}
