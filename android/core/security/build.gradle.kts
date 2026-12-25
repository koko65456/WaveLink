plugins {
    alias(libs.plugins.android.library)
}

android {
    namespace = "com.wavelink.core.security"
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
    api(libs.bouncycastle.prov)
    testImplementation(libs.junit)
}
