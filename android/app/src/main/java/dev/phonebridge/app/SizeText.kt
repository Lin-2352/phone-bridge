package dev.phonebridge.app

import java.math.BigDecimal
import java.math.RoundingMode

private val UNITS = listOf("KB", "MB", "GB")

/**
 * The one way a size is written on screen (COMPONENTS C8.1): decimal units, one decimal under 10 and none above:
 * "820 B", "20 KB", "9.5 MB", "1.2 GB". The choice is made after rounding, so 9.96 MB reads "10 MB" and 999.9 KB
 * "1.0 MB". Ties round to even on the exact binary value, as Rust's `{:.1}` does.
 */
fun sizeText(bytes: Long): String {
    if (bytes < 1000) return "${bytes.coerceAtLeast(0)} B"
    var div = 1000.0
    for ((i, unit) in UNITS.withIndex()) {
        val v = BigDecimal(bytes / div)
        val one = v.setScale(1, RoundingMode.HALF_EVEN)
        if (one < BigDecimal.TEN) return "${one.toPlainString()} $unit"
        val whole = v.setScale(0, RoundingMode.HALF_EVEN)
        if (whole < BigDecimal(1000) || i == UNITS.lastIndex) return "${whole.toPlainString()} $unit"
        div *= 1000.0
    }
    error("not reached")
}
