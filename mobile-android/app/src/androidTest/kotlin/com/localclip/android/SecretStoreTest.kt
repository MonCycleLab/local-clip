package com.localclip.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.localclip.android.store.GroupSecret
import com.localclip.android.store.KeystoreSecretStore
import com.localclip.android.store.SecretRead
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Plan §7.2 with the real Android Keystore. */
@RunWith(AndroidJUnit4::class)
class SecretStoreTest {
    private val dir = InstrumentationRegistry.getInstrumentation().targetContext.filesDir

    @Test
    fun round_trip_corrupt_and_missing() {
        val file = File(dir, "secret-test.bin").apply { delete() }
        val store = KeystoreSecretStore(file, alias = "localclip.test")
        assertEquals(SecretRead.None, store.load())

        val s = GroupSecret(code = "427315", groupId = "g1")
        store.save(s)
        assertEquals(SecretRead.Ok(s), store.load())
        assertFalse(String(file.readBytes(), Charsets.ISO_8859_1).contains("427315"))

        file.writeBytes(file.readBytes().also { it[it.size - 1] = (it[it.size - 1] + 1).toByte() })
        assertEquals(SecretRead.Unreadable, store.load())

        store.clear()
        assertEquals(SecretRead.None, store.load())
    }
}
