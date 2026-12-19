package com.droidbridge.standalone.product.update

import com.droidbridge.standalone.product.release.ReleaseArtifact
import com.droidbridge.standalone.product.release.ReleaseClassification
import com.droidbridge.standalone.product.release.ReleaseConfig
import com.droidbridge.standalone.product.release.ReleaseHash
import com.droidbridge.standalone.product.release.ReleaseManifest
import com.droidbridge.standalone.product.release.ReleaseManifests
import com.droidbridge.standalone.product.release.ReleaseRejected
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import java.net.URI
import java.net.URL
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import javax.net.ssl.HttpsURLConnection
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.withContext

/** One bounded HTTPS read; implementations enforce the S-DIST-001 host policy on every hop. */
interface ReleaseTransport {
    fun <T> get(url: String, maxBytes: Long, read: (InputStream) -> T): T
}

/** Platform HttpsURLConnection with manual, allow-listed redirects and no retry (S-UPD-001). */
object HttpsReleaseTransport : ReleaseTransport {
    private const val CONNECT_TIMEOUT_MILLIS = 15_000
    private const val READ_TIMEOUT_MILLIS = 30_000
    private const val MAX_REDIRECTS = 5

    override fun <T> get(url: String, maxBytes: Long, read: (InputStream) -> T): T {
        var current = url
        repeat(MAX_REDIRECTS + 1) {
            if (!ReleaseManifests.allowedUrl(current)) throw ReleaseRejected("release host is not allowed")
            val connection = URL(current).openConnection() as HttpsURLConnection
            try {
                connection.instanceFollowRedirects = false
                connection.connectTimeout = CONNECT_TIMEOUT_MILLIS
                connection.readTimeout = READ_TIMEOUT_MILLIS
                connection.useCaches = false
                when (val code = connection.responseCode) {
                    HttpsURLConnection.HTTP_OK -> {
                        val declared = connection.contentLengthLong
                        if (declared > maxBytes) throw ReleaseRejected("release download exceeds its bound")
                        return connection.inputStream.use { stream -> read(BoundedInputStream(stream, maxBytes)) }
                    }
                    in 301..308 -> {
                        val location = connection.getHeaderField("Location") ?: throw IOException("redirect without Location")
                        current = URI(current).resolve(location).toString()
                    }
                    else -> throw HttpStatusException(code)
                }
            } finally {
                connection.disconnect()
            }
        }
        throw IOException("too many release redirects")
    }
}

private class BoundedInputStream(private val delegate: InputStream, private val limit: Long) : InputStream() {
    private var count = 0L

    override fun read(): Int = delegate.read().also { if (it >= 0) consumed(1) }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int =
        delegate.read(buffer, offset, length).also { if (it > 0) consumed(it.toLong()) }

    private fun consumed(bytes: Long) {
        count += bytes
        if (count > limit) throw ReleaseRejected("release download exceeds its bound")
    }

    override fun close() = delegate.close()
}

sealed interface UpdateCheck {
    data object Unconfigured : UpdateCheck
    data object Idle : UpdateCheck
    data object Checking : UpdateCheck
    class Failed(val failure: UpdateFailureInfo) : UpdateCheck
    /** A verified classification plus the exact signed bytes the Runtime re-verifies before maintenance. */
    class Checked(val classification: ReleaseClassification, val manifest: ByteArray, val signature: ByteArray) : UpdateCheck
}

/** Artifacts already verified against the signed manifest and renamed into the update cache. */
data class VerifiedDownloads(val manifest: ReleaseManifest, val apk: File)

data class UpdateState(
    val check: UpdateCheck,
    /** How much of the running download has arrived. */
    val downloadPercent: Int? = null,
    val downloadFailure: UpdateFailureInfo? = null,
    val downloads: VerifiedDownloads? = null,
) {
    val downloading: Boolean
        get() = downloadPercent != null

    val downloadFailed: Boolean
        get() = downloadFailure != null

    /** The `ui.product.v1` Home slot input: a completed verified check found a newer release. */
    val newerVersionAvailable: Boolean
        get() = (check as? UpdateCheck.Checked)?.classification is ReleaseClassification.ProductUpdate
}

/**
 * The default-process S-UPD-001 update state machine. It never writes maintenance authority;
 * installation starts only from the Runtime HostController after an explicit user action.
 */
class UpdateManager(
    private val config: ReleaseConfig,
    private val installedVersionCode: Long,
    private val cacheRoot: File,
    private val transport: ReleaseTransport = HttpsReleaseTransport,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    private val mutableState = MutableStateFlow(
        UpdateState(if (config is ReleaseConfig.Configured) UpdateCheck.Idle else UpdateCheck.Unconfigured),
    )
    val state: StateFlow<UpdateState> = mutableState.asStateFlow()

    /**
     * Checks and downloads run one at a time, so a finished download always belongs to the release
     * shown beside it. The caller's scope must outlive the page that asked.
     */
    private val operation = Mutex()

    suspend fun check() {
        val configured = config as? ReleaseConfig.Configured ?: return
        operation.runIfFree { check(configured) }
    }

    private suspend fun check(configured: ReleaseConfig.Configured) {
        mutableState.update { it.copy(check = UpdateCheck.Checking, downloadFailure = null) }
        val result = withContext(Dispatchers.IO) {
            runCatching {
                val bytes = atStage("fetch_manifest") {
                    transport.get(configured.abiManifestUrl, ReleaseManifests.MAX_METADATA_BYTES.toLong()) { it.readBytes() }
                }
                val signature = atStage("fetch_signature") {
                    transport.get(configured.abiManifestUrl + ".sig", ReleaseManifests.MAX_METADATA_BYTES.toLong()) { it.readBytes() }
                }
                atStage("verify_manifest") {
                    UpdateCheck.Checked(
                        ReleaseManifests.classify(ReleaseManifests.verify(configured, bytes, signature), installedVersionCode),
                        bytes,
                        signature,
                    )
                }
            }
        }
        mutableState.update { current ->
            val checked = result.getOrNull()
            val downloads = current.downloads?.takeIf { prior ->
                checked?.classification.manifestOrNull()?.let { it == prior.manifest } == true
            }
            current.copy(
                check = checked ?: UpdateCheck.Failed(failureOf(checkedFailure(result))),
                downloads = downloads,
            )
        }
    }

    /** Downloads the APK of a verified product update. */
    suspend fun download() = operation.runIfFree { downloadChecked() }

    private suspend fun downloadChecked() {
        val checked = (mutableState.value.check as? UpdateCheck.Checked)?.classification
        val manifest = (checked as? ReleaseClassification.ProductUpdate)?.manifest ?: return
        mutableState.update { it.copy(downloadPercent = 0, downloadFailure = null) }
        val result = withContext(Dispatchers.IO) {
            runCatching { VerifiedDownloads(manifest, fetchVerified(manifest.version, manifest.apk)) }
        }
        mutableState.update { current ->
            current.copy(
                downloadPercent = null,
                downloadFailure = result.exceptionOrNull()?.let(::failureOf),
                downloads = result.getOrNull() ?: current.downloads,
            )
        }
    }

    private fun fetchVerified(version: String, artifact: ReleaseArtifact): File {
        val directory = File(cacheRoot, version)
        val target = File(directory, artifact.name)
        if (target.isFile && target.length() == artifact.size && ReleaseHash.sha256(target) == artifact.sha256) return target
        val part = File(directory, ".${artifact.name}.part")
        val digest = MessageDigest.getInstance("SHA-256")
        var written = 0L
        atStage("download_apk") {
            if (!directory.isDirectory && !directory.mkdirs()) throw IOException("update cache is unavailable")
            part.delete()
            transport.get(artifact.url, artifact.size) { input ->
                part.outputStream().use { output ->
                    val buffer = ByteArray(64 * 1024)
                    while (true) {
                        val read = input.read(buffer)
                        if (read < 0) break
                        digest.update(buffer, 0, read)
                        output.write(buffer, 0, read)
                        written += read
                        val percent = (written * 100 / artifact.size).toInt()
                        mutableState.update { if (it.downloadPercent == percent) it else it.copy(downloadPercent = percent) }
                    }
                    output.fd.sync()
                }
            }
        }
        atStage("verify_apk") {
            val actual = digest.digest().joinToString("") { "%02x".format(it) }
            if (written != artifact.size || actual != artifact.sha256) {
                part.delete()
                throw ReleaseRejected("downloaded ${artifact.name} does not match the signed manifest")
            }
            Files.move(part.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
        }
        return target
    }

    fun refreshDownloads() {
        mutableState.update { current ->
            current.copy(downloads = current.downloads?.takeIf { it.apk.isFile })
        }
    }

    private suspend fun Mutex.runIfFree(run: suspend () -> Unit) {
        if (!tryLock()) return
        try {
            run()
        } finally {
            unlock()
        }
    }

    private fun checkedFailure(result: Result<UpdateCheck.Checked>): Throwable =
        result.exceptionOrNull() ?: IllegalStateException("check reported a failure without one")

    private fun ReleaseClassification?.manifestOrNull(): ReleaseManifest? = when (this) {
        is ReleaseClassification.ProductUpdate -> manifest
        else -> null
    }
}
