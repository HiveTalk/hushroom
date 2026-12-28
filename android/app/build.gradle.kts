import java.util.Properties

plugins {
    id("com.android.application")
}

val gpuiMobileSrc = providers.gradleProperty("gpuiMobileSrc")
    .orElse(providers.environmentVariable("GPUI_MOBILE_SRC"))
    .orNull

// Release signing: key.properties (gitignored) or ANDROID_KEY* env vars hold
// storeFile/storePassword/keyAlias/keyPassword. Without all four, release
// builds stay unsigned — fine for local size checks, not installable.
val keystoreProperties = Properties().apply {
    val file = rootProject.file("key.properties")
    if (file.exists()) {
        file.inputStream().use { load(it) }
    }
}
fun signingValue(propKey: String, envKey: String): String? =
    keystoreProperties.getProperty(propKey)?.takeIf { it.isNotEmpty() }
        ?: System.getenv(envKey)?.takeIf { it.isNotEmpty() }

val releaseStoreFile = signingValue("storeFile", "ANDROID_KEYSTORE_FILE")
val releaseStorePassword = signingValue("storePassword", "ANDROID_KEYSTORE_PASSWORD")
val releaseKeyAlias = signingValue("keyAlias", "ANDROID_KEY_ALIAS")
val releaseKeyPassword = signingValue("keyPassword", "ANDROID_KEY_PASSWORD")
val hasReleaseKey = releaseStoreFile != null &&
    releaseStorePassword != null &&
    releaseKeyAlias != null &&
    releaseKeyPassword != null

// Version comes from the root Cargo.toml so the crate, desktop releases and
// the APK never drift. versionCode is monotonic semver: it must grow every
// release (Android updates and store catalogs both require it).
val cargoVersion = run {
    val toml = rootProject.file("../Cargo.toml").readText()
    Regex("""(?m)^version\s*=\s*"([^"]+)"""").find(toml)?.groupValues?.get(1) ?: "0.0.0"
}
val semverParts = Regex("""^(\d+)\.(\d+)\.(\d+)""").find(cargoVersion)
val appVersionCode = semverParts?.let {
    it.groupValues[1].toInt() * 1_000_000 +
        it.groupValues[2].toInt() * 1_000 +
        it.groupValues[3].toInt()
} ?: 1

android {
    namespace = "org.hivetalk.hushroom"
    compileSdk = 36

    defaultConfig {
        applicationId = "org.hivetalk.hushroom"
        minSdk = 26
        targetSdk = 36
        versionCode = appVersionCode
        versionName = cargoVersion

        ndk {
            abiFilters += listOf("arm64-v8a")
        }

        manifestPlaceholders["nativeLibraryName"] = "hushroom_android"
    }

    signingConfigs {
        if (hasReleaseKey) {
            create("release") {
                storeFile = rootProject.file(releaseStoreFile!!)
                storePassword = releaseStorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        release {
            if (hasReleaseKey) {
                signingConfig = signingConfigs.getByName("release")
            }
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
        debug {
            isDebuggable = true
            isJniDebuggable = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDirs("src/main/jniLibs")
            if (gpuiMobileSrc != null) {
                val srcDir = file(gpuiMobileSrc)
                java.srcDir(File(srcDir, "android/java"))
                listOf(
                    "clipboard",
                    "deeplink",
                    "file_selector",
                    "notifications",
                    "permission_handler",
                ).forEach { pkg ->
                    val pkgJava = File(srcDir, "packages/$pkg/java")
                    if (pkgJava.isDirectory) {
                        java.srcDir(pkgJava)
                    }
                }
            }
        }
    }

    packaging {
        jniLibs {
            // Compress the 74 MB native lib inside the APK: Obtainium users
            // download over mobile data, and Android extracts at install.
            useLegacyPackaging = true
            keepDebugSymbols += listOf(
                "*/arm64-v8a/libhushroom_android.so",
                "*/x86_64/libhushroom_android.so"
            )
        }
    }

    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
}

dependencies {
    implementation(fileTree(mapOf("dir" to "libs", "include" to listOf("*.jar"))))
    implementation("androidx.core:core:1.12.0")
    implementation("androidx.core:core-splashscreen:1.0.1")
    implementation("androidx.work:work-runtime:2.10.0")
}
