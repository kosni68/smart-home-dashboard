plugins {
    alias(libs.plugins.android.application) apply false
    // AGP 9 compile lui-même le Kotlin du module Android (« built-in Kotlin ») ; le
    // plugin Kotlin JVM sert au module :core et fixe la version du compilateur.
    alias(libs.plugins.kotlin.jvm) apply false
    alias(libs.plugins.kotlin.compose) apply false
}
