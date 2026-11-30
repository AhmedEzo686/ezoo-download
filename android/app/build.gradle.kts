plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("com.chaquo.python")
}

// the version of the whole program (the workspace's Cargo.toml)
val ezooVersion: String = Regex("""(?m)^version\s*=\s*"([^"]+)"""")
    .find(rootProject.file("../Cargo.toml").readText())?.groupValues?.get(1) ?: "0.0.0"
val ezooCode: Int = ezooVersion.split(".").map { it.toIntOrNull() ?: 0 }
    .let { (it.getOrElse(0) { 0 } * 10000) + (it.getOrElse(1) { 0 } * 100) + it.getOrElse(2) { 0 } }

android {
    namespace = "com.ezoo.download"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.ezoo.download"
        minSdk = 24
        targetSdk = 35
        versionCode = ezooCode
        versionName = ezooVersion
        // nearly every phone (arm64) and the older ones (32-bit arm)
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a")
        }
    }

    // test builds: the same key every build (the CI keeps it), so each
    // new test APK installs over the last one
    val testKey = System.getenv("EZOO_TEST_KEYSTORE")?.let { file(it) }?.takeIf { it.isFile }
    // the official key (the repository's secrets; never in the repository):
    // every official version is signed with it, or phones refuse the update
    val releaseKey = System.getenv("EZOO_RELEASE_KEYSTORE")?.let { file(it) }?.takeIf { it.isFile }
    signingConfigs {
        if (releaseKey != null) {
            create("official") {
                storeFile = releaseKey
                storePassword = System.getenv("EZOO_RELEASE_STORE_PASSWORD")
                keyAlias = System.getenv("EZOO_RELEASE_KEY_ALIAS")
                keyPassword = System.getenv("EZOO_RELEASE_KEY_PASSWORD")
            }
        }
        if (testKey != null) {
            create("test") {
                storeFile = testKey
                storePassword = "android"
                keyAlias = "ezoo-test"
                keyPassword = "android"
            }
        }
    }

    buildTypes {
        debug {
            if (testKey != null) signingConfig = signingConfigs.getByName("test")
        }
        release {
            isMinifyEnabled = false
            signingConfig = when {
                releaseKey != null -> signingConfigs.getByName("official")
                // a preview of the release build, with the test key
                testKey != null -> signingConfigs.getByName("test")
                else -> null
            }
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    buildFeatures {
        compose = true
    }
    // official versions: one APK per processor (half the size each); the
    // app downloads the one of its phone when it updates itself
    splits {
        abi {
            isEnable = System.getenv("EZOO_SPLIT") == "1"
            reset()
            include("arm64-v8a", "armeabi-v7a")
            isUniversalApk = true
        }
    }
    packaging {
        // the libraries are put in the app's folder on the phone: ffmpeg
        // (libffmpeg.so) is a program, run from there
        jniLibs.useLegacyPackaging = true
    }
}

// yt-dlp (it finds the video and its qualities on video pages), with
// Python 3.11 (the newest one that also runs on 32-bit phones); the newest yt-dlp of the day of the build
chaquopy {
    defaultConfig {
        version = "3.11"
        pip {
            install("yt-dlp")
            install("yt-dlp-ejs")
            install("certifi")
            install("requests")
            install("urllib3")
            install("websockets")
            install("mutagen")
        }
    }
}

dependencies {
    val bom = platform("androidx.compose:compose-bom:2025.05.01")
    implementation(bom)
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.0")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-core")
    // the browser: page fixes that run before the page's own scripts
    implementation("androidx.webkit:webkit:1.13.0")
}
