package org.lyris.client

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.net.InetAddress
import java.net.URI
import java.security.KeyStore
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.PBEKeySpec
import javax.crypto.spec.SecretKeySpec
import javax.net.ssl.HttpsURLConnection

const val MAX_CONFIG = 1_048_576
const val NODE_URI = "lyris://v1/"
const val INVITE_URI = "lyris://enroll/"
private const val KEY = "lyris.profiles.v1"
val MODES = listOf("proxy", "rules", "direct")
val PRESETS = listOf("auto", "balanced", "performance", "latency", "weak", "power", "custom")
private fun encode(bytes: ByteArray) = Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
private fun decode(text: String): ByteArray = Base64.getUrlDecoder().decode(text).also {
    require(encode(it) == text)
}

fun InputStream.bounded(limit: Int = MAX_CONFIG): ByteArray {
    val result = ByteArrayOutputStream()
    val buffer = ByteArray(8192)
    while (true) {
        val n = read(buffer)
        if (n < 0) return result.toByteArray()
        require(result.size() + n <= limit)
        result.write(buffer, 0, n)
    }
}

private fun safeLabel(v: String) = v.length in 1..64 && v.isNotBlank() &&
    v.none { it.isISOControl() || Character.getType(it) == Character.FORMAT.toInt() }

private fun endpoint(v: String) {
    val uri = URI("tcp://$v")
    require(uri.port in 1..65535 && !uri.host.isNullOrBlank() && uri.userInfo == null &&
        uri.rawQuery == null && uri.fragment == null && uri.path.isNullOrEmpty())
}

// Android's JSON reader is recursive and also accepts comments and single-quoted
// strings. Restrict the lexical envelope before handing it downloaded input.
internal fun boundedJson(raw: String): String {
    require(raw.length in 1..MAX_CONFIG)
    var quoted = false
    var escaped = false
    var depth = 0
    for (c in raw) {
        if (quoted) {
            when {
                escaped -> escaped = false
                c == '\\' -> escaped = true
                c == '"' -> quoted = false
                c.isISOControl() -> error("control character")
            }
        } else when (c) {
            '"' -> quoted = true
            '{', '[' -> require(++depth <= 32)
            '}', ']' -> require(--depth >= 0)
            '/', '\'', '#' -> error("non-JSON syntax")
        }
    }
    require(!quoted && depth == 0)
    return raw
}

private fun nodeJson(raw: String): JSONObject {
    val j = JSONObject(boundedJson(raw))
    val required = setOf("name", "addr", "server_name", "ca", "cert", "key")
    require(j.keys().asSequence().all { it in required || it == "transport" })
    require(required.all { j.get(it) is String })
    val name = j.getString("name")
    require(safeLabel(name) && name !in listOf("direct", "proxy", "block"))
    endpoint(j.getString("addr"))
    require(j.getString("server_name").matches(Regex("[0-9a-zA-Z.:_-]{1,253}")))
    require(j.optString("transport", "quic") in setOf("quic", "tcp", "auto"))
    for (key in listOf("ca", "cert", "key")) {
        require(decode(j.getString(key)).size in 32..16384)
    }
    return j
}

class Node(raw: String, val group: String = "") {
    private val json = nodeJson(raw)
    val name = json.getString("name")
    val address = json.getString("addr")
    val transport = json.optString("transport", "quic")
    val uri get() = NODE_URI + encode(json.toString().toByteArray())
    fun fields() = JSONObject(json.toString())
    fun edited(name: String, address: String, protocol: String, group: String) =
        Node(fields().put("name", name).put("addr", address).put("transport", protocol).toString(), group)
    init { require(group.isEmpty() || safeLabel(group)) }
}

fun parseNodes(raw: String): List<Node> {
    require(raw.toByteArray().size in 1..MAX_CONFIG)
    val text = raw.trim()
    val nodes = if (text.startsWith('{')) {
        val json = JSONObject(boundedJson(text))
        val entries = json.optJSONArray("nodes")
        if (entries != null) List(entries.length()) { Node(entries.getJSONObject(it).toString()) }
        else listOf(Node(text))
    } else {
        text.lineSequence().map(String::trim).filter(String::isNotEmpty).map {
            require(it.startsWith(NODE_URI))
            Node(decode(it.removePrefix(NODE_URI)).decodeToString(throwOnInvalidSequence = true))
        }.toList()
    }
    require(nodes.size in 1..128 && nodes.distinctBy { it.name }.size == nodes.size)
    return nodes
}

fun invitationAddress(uri: String): String {
    require(uri.startsWith(INVITE_URI) && uri.length <= 8192)
    val json = JSONObject(boundedJson(decode(uri.removePrefix(INVITE_URI)).decodeToString(throwOnInvalidSequence = true)))
    require(decode(json.getString("token")).size == 32)
    return json.getString("addr").also(::endpoint)
}

fun fetchNodes(url: String): List<Node> {
    val uri = URI(url)
    require(uri.scheme == "https" && uri.userInfo == null && uri.fragment == null && !uri.host.isNullOrBlank())
    require(InetAddress.getAllByName(uri.host).all {
        !it.isLoopbackAddress && !it.isAnyLocalAddress && !it.isLinkLocalAddress &&
            !it.isSiteLocalAddress && !it.isMulticastAddress &&
            !(it.address.size == 16 && (it.address[0].toInt() and 254) == 252)
    })
    val conn = uri.toURL().openConnection() as HttpsURLConnection
    return try {
        conn.instanceFollowRedirects = false
        conn.connectTimeout = 7_000
        conn.readTimeout = 7_000
        conn.useCaches = false
        require(conn.responseCode == 200 && conn.contentLengthLong <= MAX_CONFIG)
        parseNodes(conn.inputStream.use { it.bounded().decodeToString(throwOnInvalidSequence = true) })
    } finally {
        conn.disconnect()
    }
}

data class Profile(
    val nodes: List<Node> = emptyList(),
    val mode: String = "proxy",
    val preset: String = "auto",
    val root: Boolean = false,
    val lan: Boolean = true,
    val appMode: String = "all",
    val packages: Set<String> = emptySet(),
    val rules: String = "[]",
    val dns: String = "",
    val custom: String = "",
    val upstreams: String = "{}",
    val theme: String = "system",
    val accent: String = "jade",
    val language: String = "system",
    val startOnBoot: Boolean = false,
    val subscription: String = "",
    val localPort: Int = 1080,
    val dnsPort: Int = 1053,
    val limits: Int = 256,
) {
    init {
        require(mode in MODES && preset in PRESETS && appMode in listOf("all", "include", "exclude"))
        require(nodes.size <= 128 && nodes.distinctBy { it.name }.size == nodes.size)
        require(packages.size <= 512 && packages.all { it.matches(Regex("[A-Za-z0-9_.]{1,255}")) })
        require(localPort in 1024..65535 && dnsPort in 1024..65535 && localPort != dnsPort)
        require(limits in 1..65536 && subscription.length <= 4096)
        require(theme in listOf("system", "light", "dark", "black"))
        require(language in listOf("system", "zh", "en"))
        require(accent in listOf("jade", "blue", "rose", "dynamic") || accent.matches(Regex("#[0-9a-fA-F]{6}")))
        val a = JSONArray(boundedJson(rules))
        require(a.length() <= 1024)
        for (i in 0 until a.length()) {
            require(a.getJSONObject(i).getString("outbound").isNotBlank())
        }
        if (dns.isNotBlank()) JSONObject(boundedJson(dns))
        if (custom.isNotBlank()) JSONObject(boundedJson(custom))
        JSONObject(boundedJson(upstreams))
    }

    fun selected(node: Node) = copy(nodes = listOf(node) + nodes.filterNot { it.name == node.name })
    fun merged(incoming: List<Node>): Profile {
        val replacements = incoming.associateBy { it.name }
        return copy(nodes = nodes.map { replacements[it.name] ?: it } +
            incoming.filter { c -> nodes.none { it.name == c.name } })
    }

    fun guardArgs(uids: Set<Int>, own: Int): List<String> = buildList {
        require(own > 0 && uids.all { it > 0 && it != own })
        if (appMode != "all") {
            require(uids.isNotEmpty())
            add("--$appMode")
            add(uids.sorted().joinToString(","))
        }
        if (lan) add("--lan")
    }

    fun runtime(dir: File): String {
        require(mode == "direct" || nodes.isNotEmpty())
        return JSONObject()
            .put("listen", "127.0.0.1:$localPort")
            .put("dns_listen", "127.0.0.1:$dnsPort")
            .put("control", File(dir, "control.sock").absolutePath)
            .put("nodes", JSONArray(nodes.map { it.fields() }))
            .put("mode", mode).put("preset", preset).put("transparent", root)
            .put("rules", JSONArray(rules)).put("max_connections", limits)
            .put("upstreams", JSONObject(upstreams)).apply {
                if (root) put("guard", File(dir, "guard.sock").absolutePath)
                if (dns.isNotBlank()) put("dns", JSONObject(dns))
                if (preset == "custom") put("custom", JSONObject(custom))
            }.toString().also { require(it.toByteArray().size <= MAX_CONFIG) }
    }

    fun serialize(): ByteArray = JSONObject()
        .put("v", 1).put("mode", mode).put("preset", preset).put("root", root)
        .put("lan", lan).put("appMode", appMode).put("packages", JSONArray(packages.toList()))
        .put("rules", rules).put("dns", dns).put("custom", custom).put("upstreams", upstreams)
        .put("theme", theme).put("accent", accent).put("language", language)
        .put("startOnBoot", startOnBoot).put("subscription", subscription)
        .put("localPort", localPort).put("dnsPort", dnsPort).put("limits", limits)
        .put("nodes", JSONArray(nodes.map { it.fields().put("group", it.group) }))
        .toString().toByteArray().also { require(it.size <= MAX_CONFIG) }

    companion object {
        fun deserialize(raw: ByteArray): Profile {
            val j = JSONObject(boundedJson(raw.decodeToString(throwOnInvalidSequence = true)))
            require(j.getInt("v") == 1)
            val a = j.getJSONArray("nodes")
            val p = j.getJSONArray("packages")
            return Profile(
                nodes = List(a.length()) {
                    val n = a.getJSONObject(it)
                    val g = n.remove("group") as String
                    Node(n.toString(), g)
                },
                mode = j.getString("mode"), preset = j.getString("preset"), root = j.getBoolean("root"),
                lan = j.getBoolean("lan"), appMode = j.getString("appMode"),
                packages = List(p.length()) { p.getString(it) }.toSet(),
                rules = j.getString("rules"), dns = j.getString("dns"), custom = j.getString("custom"),
                upstreams = j.getString("upstreams"), theme = j.getString("theme"),
                accent = j.getString("accent"), language = j.getString("language"),
                startOnBoot = j.getBoolean("startOnBoot"), subscription = j.getString("subscription"),
                localPort = j.getInt("localPort"), dnsPort = j.getInt("dnsPort"), limits = j.getInt("limits"),
            )
        }
    }
}

object Vault {
    private fun key(create: Boolean): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(KEY, null) as? SecretKey)?.let { return it }
        require(create)
        val keygen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        keygen.init(
            KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256).build(),
        )
        return keygen.generateKey()
    }

    private fun seal(key: SecretKey, plain: ByteArray): ByteArray {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        require(cipher.iv.size == 12)
        cipher.updateAAD(KEY.toByteArray())
        return cipher.iv + cipher.doFinal(plain)
    }

    private fun open(key: SecretKey, sealed: ByteArray): Profile {
        require(sealed.size in 29..MAX_CONFIG + 28)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, sealed.copyOfRange(0, 12)))
        cipher.updateAAD(KEY.toByteArray())
        return Profile.deserialize(cipher.doFinal(sealed, 12, sealed.size - 12))
    }

    private fun file(ctx: Context) = AtomicFile(File(ctx.noBackupFilesDir, "profile.v1"))

    @Synchronized
    fun load(ctx: Context): Profile {
        val f = file(ctx)
        if (!f.baseFile.exists() && !File(f.baseFile.path + ".bak").exists()) return Profile()
        return open(key(false), f.openRead().use { it.bounded(MAX_CONFIG + 28) })
    }

    @Synchronized
    fun save(ctx: Context, profile: Profile) {
        val f = file(ctx)
        val data = seal(key(!f.baseFile.exists()), profile.serialize())
        val out = f.startWrite()
        try {
            out.write(data)
            f.finishWrite(out)
        } catch (error: Exception) {
            f.failWrite(out)
            throw error
        }
    }

    private fun derive(password: String, salt: ByteArray): SecretKey {
        require(password.length >= 12)
        val spec = PBEKeySpec(password.toCharArray(), salt, 600_000, 256)
        return try {
            SecretKeySpec(SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256").generateSecret(spec).encoded, "AES")
        } finally {
            spec.clearPassword()
        }
    }

    fun backup(profile: Profile, password: String): ByteArray {
        val salt = ByteArray(16).also(SecureRandom()::nextBytes)
        return "LYR1".toByteArray() + salt + seal(derive(password, salt), profile.serialize())
    }

    fun restore(raw: ByteArray, password: String): Profile {
        require(raw.size in 49..MAX_CONFIG + 48 && raw.copyOf(4).contentEquals("LYR1".toByteArray()))
        val profile = open(derive(password, raw.copyOfRange(4, 20)), raw.copyOfRange(20, raw.size))
        // A restored file never opts the receiving phone into privilege or persistence.
        return profile.copy(root = false, startOnBoot = false)
    }
}
