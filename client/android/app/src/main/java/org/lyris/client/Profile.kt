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
const val WEB_URI = "lyris://w/"
const val SHORT_URI = "lyris://s/"
fun isInvitation(text: String) = text.startsWith(INVITE_URI) || text.startsWith(SHORT_URI) || text.startsWith(WEB_URI)
private const val KEY = "lyris.profiles.v1"
val MODES = listOf("proxy", "rules", "mainland", "direct")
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
    require(j.optString("transport", "quic") in setOf("quic", "tcp", "auto", "h2", "h3", "https"))
    for (key in listOf("ca", "cert", "key")) {
        require(decode(j.getString(key)).size in 32..16384)
    }
    return j
}

class Node(raw: String, val group: String = "") {
    private val json = nodeJson(raw)
    val name = json.getString("name")
    val address = json.getString("addr")
    val serverName = json.getString("server_name")
    val transport = json.optString("transport", "quic")
    private val endpoint = URI("tcp://$address")
    // A probe authenticates the node. Replacing any part of the credential
    // invalidates it, even when the label and server address stay the same.
    internal fun sameConfig(other: Node) = this === other || (
        name == other.name && address == other.address && serverName == other.serverName &&
            transport == other.transport && json.getString("ca") == other.json.getString("ca") &&
            json.getString("cert") == other.json.getString("cert") && json.getString("key") == other.json.getString("key")
        )

    internal fun sameEndpoint(other: Node): Boolean {
        if (endpoint.port != other.endpoint.port) return false
        val sameHost = endpoint.host.trimEnd('.').equals(other.endpoint.host.trimEnd('.'), true)
        val sameIdentity = json.getString("ca") == other.json.getString("ca") &&
            json.getString("server_name").trimEnd('.').equals(other.json.getString("server_name").trimEnd('.'), true)
        return sameHost || sameIdentity
    }
    val uri get() = NODE_URI + encode(json.toString().toByteArray())
    fun fields() = JSONObject(json.toString())
    fun edited(name: String, address: String, protocol: String, group: String, tls: String = serverName) =
        Node(fields().put("name", name).put("addr", address).put("server_name", tls).put("transport", protocol).toString(), group)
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
    if (uri.startsWith(SHORT_URI) || uri.startsWith(WEB_URI)) {
        require(uri.length <= 400)
        val parts = uri.substring(SHORT_URI.length).split('/')
        require(parts.size == 3 && parts[0].length <= 260)
        endpoint(parts[0])
        require(parts[0].all { it in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._:[]" })
        for (part in parts.drop(1)) require(part.length == 43 && decode(part).size == 32)
        return parts[0]
    }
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

data class NodeChain(val name: String, val hops: List<String>) {
    init {
        require(safeLabel(name))
        require(hops.size in 2..4 && hops.distinct().size == hops.size)
    }

    fun validate(nodes: List<Node>) {
        val members = hops.map { name -> nodes.single { it.name == name } }
        members.forEachIndexed { i, member ->
            require(members.take(i).none { it.sameEndpoint(member) })
        }
    }

    val path: String get() = hops.joinToString(" → ")
}

internal fun <T> List<T>.moveHop(from: Int, to: Int): List<T> {
    require(from in indices && to in indices)
    return toMutableList().apply { add(to, removeAt(from)) }
}

internal fun hasRetiredConditions(value: Any): Boolean = when (value) {
    is JSONObject -> value.keys().asSequence().any { it == "uid" || it == "package" || hasRetiredConditions(value.get(it)) }
    is JSONArray -> (0 until value.length()).any { hasRetiredConditions(value.get(it)) }
    else -> false
}

internal val networkModes = listOf("vpn_mode", "root_mode", "local_mode")
internal val sharingKinds = listOf("wifi", "usb", "bluetooth", "ethernet")

data class Profile(
    val nodes: List<Node> = emptyList(),
    val mode: String = "proxy",
    val preset: String = "auto",
    val root: Boolean = false,
    val vpn: Boolean = false,
    val lan: Boolean = true,
    val reviewRequired: Boolean = false,
    val rules: String = "[]",
    val dns: String = "",
    val custom: String = "",
    val upstreams: String = "{}",
    val theme: String = "system",
    val accent: String = "blue",
    val language: String = "system",
    val startOnBoot: Boolean = false,
    val subscription: String = "",
    val localPort: Int = 1080,
    val dnsPort: Int = 1053,
    val limits: Int = 256,
    val chains: List<NodeChain> = emptyList(),
    val activeChain: String? = null,
    val bpf: Boolean = false,
    val rootTun: Boolean = false,
    val rootDnsV6: Boolean = true,
    val sharing: Set<String> = emptySet(),
) {
    init {
        require(!(root && vpn))
        require(!rootTun || (!bpf && sharing.isEmpty()))
        require(sharing.all { it in sharingKinds } && (!bpf || sharing.isEmpty()))
        require(mode in MODES && preset in PRESETS)
        require(nodes.size <= 128 && nodes.distinctBy { it.name }.size == nodes.size)
        require(chains.size <= 64 && chains.distinctBy { it.name }.size == chains.size)
        chains.forEach { it.validate(nodes) }
        require(activeChain == null || chains.any { it.name == activeChain })
        require(!reviewRequired || (!root && !vpn && !startOnBoot))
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

    val rootDriver get() = if (rootTun) "Root TUN" else if (bpf) "bpf2socks" else "TPROXY"

    val rootLabel get() = when {
        rootTun -> "Root · TUN"
        bpf -> "Root · eBPF"
        else -> "Root"
    }

    internal fun guardArgs(): List<String> = buildList {
        require(root && !vpn && !reviewRequired)
        if (lan) add("--lan")
        if (rootTun) add("--root-tun")
        if (bpf) add("--bpf2socks")
        if (sharing.isNotEmpty()) {
            add("--share")
            add(sharingKinds.filter { it in sharing }.joinToString(","))
        }
    }

    val chain get() = activeChain?.let { selected -> chains.single { it.name == selected } }

    fun saveChain(original: String?, item: NodeChain, activate: Boolean): Profile {
        require(original == null || chains.any { it.name == original })
        val updated = if (original == null) chains + item else chains.map { if (it.name == original) item else it }
        return copy(chains = updated, mode = if (activate && mode == "direct") "proxy" else mode,
            activeChain = if (activate || original != null && original == activeChain) item.name else activeChain)
    }

    fun activate(name: String?) = copy(activeChain = name,
        mode = if (name != null && mode == "direct") "proxy" else mode)

    fun edited(previous: String, item: Node): Profile {
        require(nodes.any { it.name == previous })
        return copy(nodes = nodes.map { if (it.name == previous) item else it }, chains = chains.map { chain ->
            chain.copy(hops = chain.hops.map { if (it == previous) item.name else it })
        })
    }

    // Used after explicit confirmation when leaving Direct or a saved chain.
    internal fun useSingleNode(node: Node): Profile {
        require(node in nodes)
        return copy(activeChain = null, mode = if (mode == "direct") "proxy" else mode).selected(node)
    }

    fun selected(node: Node): Profile {
        require(activeChain == null)
        return copy(nodes = listOf(node) + nodes.filterNot { it.name == node.name })
    }
    fun merged(incoming: List<Node>): Profile {
        val replacements = incoming.associateBy { it.name }.toMutableMap()
        val updated = nodes.map { previous ->
            val next = replacements.remove(previous.name) ?: return@map previous
            // A subscription supplies credentials, not the local organization.
            val group = next.group.ifBlank { previous.group }
            when {
                previous.group == group && previous.sameConfig(next) -> previous
                next.group == group -> next
                else -> Node(next.fields().toString(), group)
            }
        }
        return copy(nodes = updated + replacements.values)
    }

    // Ignore only fields known to be irrelevant to the current session.
    // New profile properties participate in equality (restart by default).
    internal fun needsRestart(next: Profile): Boolean {
        if (this == next) return false
        if (chain?.hops != next.chain?.hops || nodes.size != next.nodes.size ||
            nodes.indices.any { !nodes[it].sameConfig(next.nodes[it]) }) return true
        val global = mode == "direct" || mode == "proxy"
        return copy(
            nodes = next.nodes, chains = next.chains, activeChain = next.activeChain,
            rules = if (global) next.rules else rules,
            theme = next.theme, accent = next.accent, language = next.language,
            startOnBoot = next.startOnBoot, subscription = next.subscription,
        ) != next
    }

    internal fun canApplyToRoot(next: Profile) = root && next.root && !next.reviewRequired &&
        rootTun == next.rootTun && bpf == next.bpf && sharing == next.sharing && lan == next.lan && limits == next.limits && localPort == next.localPort && dnsPort == next.dnsPort

    // Give intercepted apps short-lived synthetic answers. The exit resolves
    // the original hostname when a connection is opened. Never replace a
    // configured resolver or change direct, split, VPN or shared-device DNS.
    internal val rootDomainDns get() = root && mode == "proxy" && sharing.isEmpty() &&
        nodes.isNotEmpty() && dns.isBlank()

    fun runtime(dir: File): String {
        require(!reviewRequired)
        require(!hasRetiredConditions(JSONArray(rules)))
        require(mode == "direct" || nodes.isNotEmpty())
        return JSONObject()
            .put("listen", "127.0.0.1:$localPort")
            .put("dns_listen", "127.0.0.1:$dnsPort")
            .put("control", File(dir, "control.sock").absolutePath)
            .put("nodes", JSONArray(nodes.map { it.fields() }))
            .put("mode", mode).put("preset", preset).put("transparent", root)
            .put("chain", JSONArray(chain?.hops ?: emptyList<String>()))
            .put("rules", JSONArray(rules)).put("max_connections", limits)
            .put("upstreams", JSONObject(upstreams)).apply {
                if (root) put("guard", File(dir, "guard.sock").absolutePath)
                if (rootDomainDns) put("dns", JSONObject().put("fake_ip", JSONObject().put("ttl", 5)).apply {
                    if (!rootDnsV6) put("strategy", "ipv4_only")
                })
                else if (dns.isNotBlank()) put("dns", JSONObject(dns))
                if (preset == "custom") put("custom", JSONObject(custom))
            }.toString().also { require(it.toByteArray().size <= MAX_CONFIG) }
    }

    fun serialize(): ByteArray = JSONObject()
        .put("v", 1).put("mode", mode).put("preset", preset).put("root", root).put("vpn", vpn)
        .put("lan", lan).put("reviewRequired", reviewRequired)
        .put("bpf", bpf).put("rootTun", rootTun).put("rootDnsV6", rootDnsV6).put("sharing", JSONArray(sharing.toList()))
        .put("rules", rules).put("dns", dns).put("custom", custom).put("upstreams", upstreams)
        .put("theme", theme).put("accent", accent).put("language", language)
        .put("startOnBoot", startOnBoot).put("subscription", subscription)
        .put("localPort", localPort).put("dnsPort", dnsPort).put("limits", limits)
        .put("nodes", JSONArray(nodes.map { it.fields().put("group", it.group) }))
        .put("activeChain", activeChain)
        .put("chains", JSONArray(chains.map { JSONObject().put("name", it.name).put("hops", JSONArray(it.hops)) }))
        .toString().toByteArray().also { require(it.size <= MAX_CONFIG) }

    companion object {
        fun deserialize(raw: ByteArray): Profile {
            val j = JSONObject(boundedJson(raw.decodeToString(throwOnInvalidSequence = true)))
            require(j.getInt("v") == 1)
            val a = j.getJSONArray("nodes")
            // Older restricted profiles must never silently capture the entire device.
            val restricted = j.optBoolean("reviewRequired", false) || j.optString("appMode", "all") != "all" ||
                hasRetiredConditions(JSONArray(boundedJson(j.getString("rules"))))
            val chainList = if (j.has("chains")) j.getJSONArray("chains") else JSONArray()
            return Profile(
                activeChain = if (j.has("activeChain")) j.getString("activeChain") else null,
                chains = List(chainList.length()) { index ->
                    val item = chainList.getJSONObject(index)
                    val hops = item.getJSONArray("hops")
                    NodeChain(item.getString("name"), List(hops.length()) { hops.getString(it) })
                },
                nodes = List(a.length()) {
                    val n = a.getJSONObject(it)
                    val g = n.remove("group") as String
                    Node(n.toString(), g)
                },
                mode = j.getString("mode"), preset = j.getString("preset"), root = !restricted && j.getBoolean("root"), vpn = !restricted && j.optBoolean("vpn", false),
                lan = j.getBoolean("lan"), reviewRequired = restricted,
                bpf = !restricted && j.optBoolean("bpf"),
                rootTun = !restricted && j.optBoolean("rootTun"),
                rootDnsV6 = j.optBoolean("rootDnsV6", true),
                sharing = if (restricted || !j.has("sharing")) emptySet() else j.getJSONArray("sharing").let { a ->
                    require(a.length() <= sharingKinds.size)
                    List(a.length()) { a.getString(it) }.toSet()
                },
                rules = j.getString("rules"), dns = j.getString("dns"), custom = j.getString("custom"),
                upstreams = j.getString("upstreams"), theme = j.getString("theme"),
                accent = j.getString("accent"), language = j.getString("language"),
                startOnBoot = !restricted && j.getBoolean("startOnBoot"), subscription = j.getString("subscription"),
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
        if (!f.baseFile.exists() && !File(f.baseFile.path + ".bak").exists()) return Profile(vpn = true)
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
        return profile.copy(root = false, vpn = false, startOnBoot = false, bpf = false, rootTun = false, sharing = emptySet())
    }
}
