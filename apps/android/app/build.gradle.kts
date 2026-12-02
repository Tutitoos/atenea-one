// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    // Identificador provisional del spike; el definitivo lo fija el responsable (cuenta de Google Play).
    namespace = "one.atenea.spike"
    compileSdk = 35

    defaultConfig {
        applicationId = "one.atenea.spike"
        minSdk = 26
        targetSdk = 34
        versionCode = 1
        versionName = "0.0.1-spike"
    }

    buildTypes {
        debug { isDebuggable = true }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

    // Las .so y los enlaces de Kotlin los genera scripts/mobile/android-build.sh; no se versionan.
    sourceSets["main"].jniLibs.srcDir("src/main/jniLibs")
}

dependencies {
    // UniFFI genera Kotlin sobre JNA; el aar trae libjnidispatch para Android.
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}
