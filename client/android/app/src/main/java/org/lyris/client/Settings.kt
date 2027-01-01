package org.lyris.client

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import org.json.JSONArray

// Only the JSON rule editor remains: every other settings entry was removed
// together with the Settings page. Theme, language and accent are fixed.
@Composable fun Editor(sheet: String, p: Profile, model: AppModel, dismiss: () -> Unit) {
    require(sheet == "rules")
    var text by remember { mutableStateOf(JSONArray(p.rules).toString(2)) }
    val valid = remember(text) {
        runCatching {
            val arr = JSONArray(boundedJson(text))
            arr.length() <= 1024 && (0 until arr.length()).all { arr.getJSONObject(it).getString("outbound").isNotBlank() }
        }.getOrDefault(false)
    }
    Panel(t("规则编辑器", "Rule editor"), dismiss, onApply = {
        model.save(completed = dismiss) { it.copy(rules = text) }
    }, enabled = valid) {
        Hint(rulePriority(p.mode))
        Hint(t("按数组顺序匹配。支持 all、any、not 及指定节点名的 outbound。", "Ordered array. Use all, any, not and named outbounds."))
        JsonField(text, { text = it }, "JSON")
        if (!valid) Hint(t("规则不是有效的 JSON 数组。", "Rules must be a valid JSON array."), true)
    }
}
