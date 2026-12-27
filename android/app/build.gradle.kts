plugins {
    id("com.android.application")
}

val gpuiMobileSrc = providers.gradleProperty("gpuiMobileSrc")
    .orElse(providers.environmentVariable("GPUI_MOBILE_SRC"))
    .orNull

android {
    namespace = "org.hivetalk.hushroom"
    compileSdk = 37

    defaultConfig {
        applicationId = "org.hivetalk.hushroom"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.6-phase1a"

        ndk {
            abiFilters += listOf("arm64-v8a")
        }

        manifestPlaceholders["nativeLibraryName"] = "hushroom_android"
    }

    buildTypes {
        release {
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
