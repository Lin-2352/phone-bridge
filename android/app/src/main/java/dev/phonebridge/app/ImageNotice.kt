package dev.phonebridge.app

/** Why a picture was not sent. Only a lost link can change by sending the same picture again. */
enum class PictureFailure { NoLink, TooLarge, NotAPicture, Off, Refused }

/** The kind of a failed send from the node's message: anything not recognised counts as a lost link. */
fun pictureFailure(error: String?): PictureFailure {
    val e = error.orEmpty().lowercase()
    return when {
        "declin" in e -> PictureFailure.Refused
        "not a picture" in e -> PictureFailure.NotAPicture
        "too large" in e || "10 mb" in e -> PictureFailure.TooLarge
        else -> PictureFailure.NoLink
    }
}

/** What to tell the user when sending a picture to the PC failed; [error] is the node's message, if any. */
fun imageSendNotice(error: String?): String = when (if (error == null) PictureFailure.NotAPicture else pictureFailure(error)) {
    PictureFailure.Refused -> "Your PC didn't take the picture. Turn on Share clipboard and Share images in $APP_NAME on the PC"
    PictureFailure.TooLarge -> "The picture is over 10 MB, so it wasn't sent"
    PictureFailure.NotAPicture -> "The picture couldn't be read, so it wasn't sent"
    else -> "Couldn't reach your PC to send the picture"
}

/** What to say about a copied picture's push that failed for the [attempt]th time, or null for nothing. */
fun pushNotice(failure: PictureSendFailure, attempt: Int): String? =
    if (failure.kind == PictureFailure.Off || retryPicture(failure.kind, attempt)) null else failure.notice

/** A picture that was not sent: the sentence for the user and why. */
data class PictureSendFailure(val notice: String, val kind: PictureFailure)

private val PNG_SIGNATURE = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)

/** Whether [b] starts with the PNG signature (anything else is converted before it is sent). */
fun isPngBytes(b: ByteArray): Boolean = b.size >= PNG_SIGNATURE.size && PNG_SIGNATURE.indices.all { b[it] == PNG_SIGNATURE[it] }
