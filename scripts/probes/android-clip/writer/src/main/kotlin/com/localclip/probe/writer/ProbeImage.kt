package com.localclip.probe.writer

import android.graphics.Bitmap
import android.graphics.Color

/** 64x48 image: left half red, right half blue. The reader checks both. */
object ProbeImage {
    const val W = 64
    const val H = 48

    fun bitmap(): Bitmap {
        val bmp = Bitmap.createBitmap(W, H, Bitmap.Config.ARGB_8888)
        for (y in 0 until H) for (x in 0 until W) {
            bmp.setPixel(x, y, if (x < W / 2) Color.RED else Color.BLUE)
        }
        return bmp
    }
}
