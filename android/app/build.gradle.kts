plugins {
    id("com.android.application")
}

android {
    namespace = "com.wetype.link"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.wetype.link"
        minSdk = 29
        targetSdk = 36
        versionCode = 7
        versionName = "0.4.1"
    }

    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "armeabi-v7a")
            isUniversalApk = true
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }
}

dependencies {
    compileOnly("io.github.libxposed:api:101.0.1")
    compileOnly("io.github.libxposed:interface:101.0.0")
    implementation("io.github.libxposed:service:101.0.0")
}
