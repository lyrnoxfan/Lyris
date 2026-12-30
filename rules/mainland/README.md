# 中国大陆路由数据 / Mainland routing data

本目录是可独立使用的离线数据包。来源为 [Loyalsoldier/v2ray-rules-dat 202612300323](https://github.com/Loyalsoldier/v2ray-rules-dat/releases/tag/202612300323)。[构建流程](https://github.com/Loyalsoldier/v2ray-rules-dat/blob/752be7fe6bb03fb565970f68b8d8d11e652d65f0/.github/workflows/run.yml)合并域名表并转发独立 GeoIP 项目的文件。Lyris 仅提取两个域名分类和一个 IP 分类。原文件和输出的 SHA-256 均记录于 [pins.json](pins.json)。下载端依据 GitHub Release API 发布的摘要核对源文件，不自动接受 latest。

This is a standalone offline data package. It contains normalized extracts from the pinned [202612300323 release](https://github.com/Loyalsoldier/v2ray-rules-dat/releases/tag/202612300323). The [upstream workflow](https://github.com/Loyalsoldier/v2ray-rules-dat/blob/752be7fe6bb03fb565970f68b8d8d11e652d65f0/.github/workflows/run.yml) assembles domain lists and redistributes GeoIP artifacts. [pins.json](pins.json) records the GitHub release asset digests and both generated SHA-256 digests. There is no runtime update or DNS lookup in this matcher.

## 许可、来源与改动 / Licensing, attribution and changes

- `domains.idx` 取自 `geosite.dat`。由 Lyris 在 2026-12-30 转为排序文本，合并相同名称，保留 CN、GEOLOCATION-!CN 及排除属性的路由语义。依 [GPL v3](LICENSE-GPL-3.0.txt) 分发该派生数据及转换工具。源数据项目包括 Loyalsoldier、V2Ray、Felix Yan 与 GFWList 贡献者。
- `networks.idx` 从 [Loyalsoldier/geoip](https://github.com/Loyalsoldier/geoip) 的 `geoip.dat` 提取 CN 分类，由 Lyris 在 2026-12-30 转为排序 CIDR 文本。CN 段来自 Yifan Gao 的 [china-operator-ip](https://github.com/gaoyifan/china-operator-ip) 中已通过 BGP 宣告的前缀，保留其 MIT 声明。网络表依 [CC BY-SA 4.0](LICENSE-CC-BY-SA-4.0.txt) 分发。
- `domains.idx` is a sorted textual rendition of the CN and GEOLOCATION-!CN categories from `geosite.dat`, with duplicate names combined. Lyris made these changes on 2026-12-30. The domain data and converter are distributed under GPL v3, with notices from Loyalsoldier, V2Ray, Felix Yan and GFWList contributors retained here.
- `networks.idx` is a sorted CIDR transcription of the CN group in Loyalsoldier/geoip, derived from BGP announcements in Yifan Gao's china-operator-ip. Lyris made this conversion on 2026-12-30. The network data is distributed under CC BY-SA 4.0 with the original MIT notice preserved.
- 两份索引本身即完整可编辑 UTF-8 源文件。分发时保留整个目录。各数据许可独立于 Lyris 应用。没有上游背书、地域准确性或持续可用性保证。
- Both indices are the complete editable UTF-8 sources of the supplied tables. Redistribute the whole directory with notices and converter. These data licenses are independent of the application. No upstream endorsement, geolocation accuracy or continued availability is implied.

下表列出核对许可与来源的仓库版本。上游工作流使用浮动输入，无法据此证明每个间接输入的构建提交。可复现转换的对象是经哈希核对的 Release 文件。

These revisions were inspected for provenance and notices. Upstream builds use moving input branches, so the exact build revision of every indirect input is unknown. The reproducible transformation begins with the two pinned release files.

| 来源 / Project | 核查版本 / Revision inspected | 声明 / Notice |
| --- | --- | --- |
| [Loyalsoldier/domain-list-custom](https://github.com/Loyalsoldier/domain-list-custom/tree/dcdb69965233daedd89d9d20a6625cfa77740015) | `dcdb69965233` | [MIT-Loyalsoldier](LICENSE-MIT-Loyalsoldier.txt) |
| [v2fly/domain-list-community](https://github.com/v2fly/domain-list-community/tree/365e53a8a2b1785bcd0f283f313d48f47a323276) | `365e53a8a2b1` | [MIT-v2fly](LICENSE-MIT-v2fly.txt) |
| [gaoyifan/china-operator-ip](https://github.com/gaoyifan/china-operator-ip/tree/74030c39ae554571790a62302d8e706cb2843d55) | `74030c39ae55` | [MIT-gaoyifan](LICENSE-MIT-gaoyifan.txt) |
| [Loyalsoldier/geoip](https://github.com/Loyalsoldier/geoip/tree/18316e94e87170d4888258b87d1920e05ff2b721) | `18316e94e871` | [CC-BY-SA-4.0](LICENSE-CC-BY-SA-4.0.txt) |
| [felixonmars/dnsmasq-china-list](https://github.com/felixonmars/dnsmasq-china-list/tree/cec9ce1eb38bc8feced1282cf494a82e4e8b1e5f) | `cec9ce1eb38b` | [WTFPL-2.0](LICENSE-WTFPL-2.0.txt) |
| [gfwlist/gfwlist](https://github.com/gfwlist/gfwlist/tree/5655e711d6ee48678d03e12865d22b0d8c908e2f) | `5655e711d6ee` | [LGPL-2.1](LICENSE-LGPL-2.1.txt) |
| [Loyalsoldier/v2ray-rules-dat](https://github.com/Loyalsoldier/v2ray-rules-dat/tree/752be7fe6bb03fb565970f68b8d8d11e652d65f0) | `752be7fe6bb0` | [GPL-3.0](LICENSE-GPL-3.0.txt) |

## 文件格式 / File format

`domains.idx` 首段每行以 `+` 或 `-` 标识直连或排除正则。其余行按域名排序，每行一个域名、一个制表符和标记集。`D` 和 `P` 分别表示直连和代理后缀，匹配完整名称及其子域名。小写 `d` 与 `p` 只匹配完整名称。任一代理标记优先。其余目标默认代理。网络表每行一个规范 CIDR，先 IPv4 后 IPv6，各自升序且无重叠。

The initial `+` and `-` records in `domains.idx` are direct and exclusion regular expressions. Sorted records follow, with a name, a tab and flags. Uppercase `D` and `P` match a suffix including its apex, while lowercase `d` and `p` match exact names only. Proxy exclusions take priority. Other destinations default to proxy. The network table has one CIDR per line, IPv4 first, ascending and disjoint within each family.

## 校验与更新 / Verification and updates

运行下列命令需在仓库根目录使用 Python 3.10+。第一条只检查离线摘要。第二条使用已下载的两个 DAT 重建，目录中应保留原始文件名。第三条通过 HTTPS 下载指定版本并重建，脚本不执行外部代码。后两条任选其一。

Use Python 3.10+ in the repository root. The first command verifies local files offline. The next two are alternative ways to reproduce the indices from original DAT files, from a local directory or via HTTPS.

```sh
python3 rules/mainland/update.py --verify
python3 rules/mainland/update.py --source-dir /path/to/pinned-dat
python3 rules/mainland/update.py
```

升级时先独立核对授权、上游差异及 [Release API](https://api.github.com/repos/Loyalsoldier/v2ray-rules-dat/releases) 上两个文件的 SHA-256。下列命令读取显式提供的标签与两个 64 位十六进制摘要。检查差异并更新本文的来源日期和归属，然后重新编译与分发。切勿直接用下载内容生成信任摘要。

For an upgrade review the licenses, upstream changes and both SHA-256 values in the release API first. Supply the new tag and two reviewed 64-digit hexadecimal digests. Review the generated changes and refresh these dates and notices. Rebuild and distribute the core and data together. Hash pinning cannot attest to the correctness of upstream data.

```sh
python3 rules/mainland/update.py --tag "$TAG" \
    --geosite-sha256 "$GEOSITE_SHA256" --geoip-sha256 "$GEOIP_SHA256"
cargo test --locked --lib mainland
cargo build --locked --release
```

也可直接编辑文本表、复核修改并更新 `pins.json` 中的 `outputs`，然后重建。保留本地分支的更新记录，运行转换器会从原数据重建。

For local adaptations edit the text tables directly, review the changes and update the output hashes in `pins.json` before rebuilding. Keep your patches separately since regeneration reads the original sources.
