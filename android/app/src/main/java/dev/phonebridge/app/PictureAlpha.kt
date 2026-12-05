package dev.phonebridge.app

/** The colour a see-through picture is laid on when it must become opaque (a JPEG has no transparency). */
const val PICTURE_BACKDROP = 0xFFFFFFFF.toInt()

/** True when any pixel is not fully opaque. */
fun hasTransparency(argb: IntArray): Boolean = argb.any { (it ushr 24) != 0xFF }

/** [argb] (straight, not premultiplied) laid over the opaque [backdrop]; the result is opaque. */
fun flattenOver(argb: Int, backdrop: Int = PICTURE_BACKDROP): Int {
    val a = argb ushr 24
    if (a == 0xFF) return argb
    fun mix(shift: Int): Int {
        val c = (argb ushr shift) and 0xFF
        val b = (backdrop ushr shift) and 0xFF
        return (c * a + b * (0xFF - a) + 0x7F) / 0xFF
    }
    return (0xFF shl 24) or (mix(16) shl 16) or (mix(8) shl 8) or mix(0)
}
