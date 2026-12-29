import org.gradle.api.tasks.testing.Test

plugins {
    id("com.android.application")
}

android {
    namespace = "com.wetype.link"
    compileSdk = 36
    testOptions.unitTests.isIncludeAndroidResources = true

    defaultConfig {
        applicationId = "com.wetype.link"
        minSdk = 29
        targetSdk = 36
        versionCode = 8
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
            // Only scripts/sign-release.sh has access to the distribution key.
            signingConfig = null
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
    implementation("androidx.core:core:1.16.0")
    compileOnly("io.github.libxposed:api:101.0.1")
    compileOnly("io.github.libxposed:interface:101.0.0")
    implementation("io.github.libxposed:service:101.0.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.16.1")
}

tasks.withType<Test>().configureEach {
    systemProperty(
        "robolectric.dependency.repo.url",
        "https://maven-central.storage-download.googleapis.com/maven2/",
    )
}
