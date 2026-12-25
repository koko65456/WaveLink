# Keep Kotlin Serialization & BouncyCastle classes intact in release builds
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt
-keepclassmembers class kotlinx.serialization.json.** { *** Companion; }
-keepclasseswithmembers class kotlinx.serialization.json.** { kotlinx.serialization.KSerializer serializer(...); }
-keep,includedescriptorclasses class com.wavelink.core.protocol.**$$serializer { *; }
-keepclassmembers class com.wavelink.core.protocol.** { *** Companion; }
-keep class org.bouncycastle.** { *; }
-dontwarn org.bouncycastle.**
