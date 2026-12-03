package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** COMPONENTS C8.1: one size formatter, decimal units, one decimal under 10 and none above. */
class SizeTextTest {
    @Test fun the_four_examples_of_the_rule() {
        assertEquals("820 B", sizeText(820))
        assertEquals("20 KB", sizeText(20_000))
        assertEquals("9.5 MB", sizeText(9_500_000))
        assertEquals("1.2 GB", sizeText(1_200_000_000))
    }

    @Test fun bytes_have_no_decimal() {
        assertEquals("0 B", sizeText(0))
        assertEquals("999 B", sizeText(999))
        // A size is never negative on screen.
        assertEquals("0 B", sizeText(-5))
    }

    @Test fun one_decimal_only_under_ten() {
        assertEquals("1.0 KB", sizeText(1_000))
        assertEquals("9.9 KB", sizeText(9_900))
        assertEquals("10 KB", sizeText(10_000))
        assertEquals("46 MB", sizeText(46_000_000))
        assertEquals("400 MB", sizeText(400_000_000))
    }

    @Test fun the_choice_is_made_after_rounding() {
        // 9.96 rounds to 10: no "10.0 MB".
        assertEquals("10 MB", sizeText(9_960_000))
        // 999.999 KB rounds to 1000: the next unit, not "1000 KB".
        assertEquals("1.0 MB", sizeText(999_999))
        assertEquals("999 KB", sizeText(999_400))
        assertEquals("1.0 GB", sizeText(999_700_000))
    }

    @Test fun gigabytes_are_the_largest_unit() {
        assertEquals("5.0 GB", sizeText(5_000_000_000))
        assertEquals("1500 GB", sizeText(1_500_000_000_000))
    }
}
