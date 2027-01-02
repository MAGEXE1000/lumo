import java.io.FileInputStream
import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val signingProps = Properties().apply {
    val localAppData = System.getenv("LOCALAPPDATA")
    val propsFile = localAppData?.let { file("$it/Lumo/keystore/signing.properties") }
    if (propsFile != null && propsFile.exists()) {
        FileInputStream(propsFile).use { load(it) }
    }
}

fun signingValue(envKey: String, propKey: String): String? =
    System.getenv(envKey)?.takeIf { it.isNotBlank() }
        ?: signingProps.getProperty(propKey)?.takeIf { it.isNotBlank() }

android {
    namespace = "com.lumo.drop"
    compileSdk = 37

    defaultConfig {
        applicationId = "com.lumo.drop"
        minSdk = 26
        targetSdk = 35
        versionCode = 6
        versionName = "1.2.2"

        androidResources {
            localeFilters += listOf("en")
        }
    }

    signingConfigs {
        val storePath = signingValue("LUMO_KEYSTORE_PATH", "storeFile")
        val storePasswordVal = signingValue("LUMO_KEYSTORE_PASSWORD", "storePassword")
        val keyAliasVal = signingValue("LUMO_KEY_ALIAS", "keyAlias")
        val keyPasswordVal = signingValue("LUMO_KEY_PASSWORD", "keyPassword")

        if (storePath != null && storePasswordVal != null && keyAliasVal != null && keyPasswordVal != null) {
            create("release") {
                storeFile = file(storePath)
                storePassword = storePasswordVal
                keyAlias = keyAliasVal
                keyPassword = keyPasswordVal
                enableV2Signing = true
                enableV3Signing = true
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
        debug {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources {
            excludes += listOf(
                "/META-INF/{AL2.0,LGPL2.1}",
                "META-INF/*.kotlin_module",
                "META-INF/DEPENDENCIES",
                "DebugProbesKt.bin"
            )
        }
    }

    testOptions {
        unitTests {
            isReturnDefaultValues = true
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")

    implementation(platform("androidx.compose:compose-bom:2026.03.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3:1.5.0")

    // Lean in-app QR scanner (zero Google Play Services!)
    implementation("androidx.camera:camera-core:1.4.2")
    implementation("androidx.camera:camera-camera2:1.4.2")
    implementation("androidx.camera:camera-lifecycle:1.4.2")
    implementation("androidx.camera:camera-view:1.4.2")
    implementation("com.google.zxing:core:3.5.3")

    testImplementation("junit:junit:4.13.2")
}
