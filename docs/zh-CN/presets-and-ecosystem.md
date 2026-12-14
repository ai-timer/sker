[English](../presets-and-ecosystem.md) | **简体中文**

# 预设库与生态指南 (Presets & Ecosystem)

Sker 内置 **7 大语言栈预设包（共 21 条确定性规则）**，同时支持从外部或企业共享 Playbook 预览、挑选并导入规则到本地定制。

---

## 1. 内置预设包总览（21 条规则）

| 预设包 | 适用语言 | Rule ID | 规则摘要 |
| :--- | :--- | :--- | :--- |
| `go` | Go | `go.no-exec-shell-c` | 禁止通过 `exec.Command` 调用 `shell -c` |
| `go` | Go | `go.no-http-default-get` | 禁止使用无超时的全局 `http.Get`（`DefaultClient`） |
| `go` | Go | `go.no-tls-insecure-skip-verify` | 禁止在 Go TLS 配置中开启 `InsecureSkipVerify` |
| `python` | Python | `py.no-eval` | 禁止在 Python 中对动态表达式调用 `eval()` |
| `python` | Python | `py.no-pickle-loads` | 禁止对不可信载荷调用 `pickle.loads()` |
| `python` | Python | `py.no-yaml-unsafe-load` | 禁止未指定 `SafeLoader` 调用 `yaml.load()` |
| `typescript` | TypeScript | `ts.no-as-any` | 禁止使用 `as any` 类型断言 |
| `typescript` | TypeScript | `ts.no-eval` | 禁止在 TypeScript 中调用 `eval()` |
| `typescript` | TypeScript | `ts.no-innerhtml-assignment` | 禁止直接赋值给 `innerHTML` |
| `java` | Java | `java.no-unsafe-deserialization` | 避免不安全的 Java `ObjectInputStream` 反序列化 |
| `java` | Java | `java.no-unsalted-md5` | 禁止在 Java 加密操作中使用已被攻破的 MD5 哈希算法 |
| `java` | Java | `java.no-xxe-injection` | 防护 `DocumentBuilderFactory` 中的 XXE 外部实体注入 |
| `sql` | SQL | `sql.injection-defense` | 防止 SQL 原始字符串拼接与经典 SQL 注入模式 |
| `sql` | SQL | `sql.limit-required` | 禁止无边界 `SELECT *` 全表扫描 |
| `sql` | SQL | `sql.no-drop-table` | 拦截 SQL 迁移中的破坏性 `DROP TABLE` |
| `dockerfile` | Dockerfile | `dockerfile.no-latest-tag` | 禁止基础镜像使用可变 `latest` 标签 |
| `dockerfile` | Dockerfile | `dockerfile.no-sensitive-secret` | 禁止在 Dockerfile 中硬编码敏感密钥或 API Token |
| `dockerfile` | Dockerfile | `dockerfile.non-root-user` | 避免容器以 `root` 用户运行 |
| `hcl` (`terraform`) | HCL / Terraform | `hcl.no-plaintext-credentials` | 禁止在 Terraform 配置中硬编码访问密钥与凭据 |
| `hcl` (`terraform`) | HCL / Terraform | `hcl.s3-no-public-read-write` | 禁止 S3 存储桶 ACL 配置为 `public-read` 或 `public-read-write` |
| `hcl` (`terraform`) | HCL / Terraform | `hcl.security-group-open-world` | 禁止安全组入站规则对 `0.0.0.0/0` 全开放 |

---

## 2. 看得见、挑得着、导得进

### 导入前预览与查看详情
```bash
# 列出全部预设包及其规则摘要
sker rule template list

# 查看指定预设包的规则详情（statement、rationale、scope）
sker rule template show go

# 查看单条规则的完整 YAML 与正反例 fixtures
sker rule template show go go.no-http-default-get --yaml --fixtures
```

### `sker init --with-presets` 一键冷启动
```bash
# 自动探测项目语言并导入对应起步预设包
sker init --with-presets
```

### 精准挑选与预览导入
```bash
# 仅预览将导入的规则，不写入磁盘
sker rule template import python --dry-run

# 仅导入指定的规则 ID
sker rule template import python --only py.no-eval,py.no-yaml-unsafe-load

# 导入后重新编译规则包
sker compile
```

---

## 3. 企业规约的两种消费方式：`extends` vs `rule template import --from`

| 对比维度 | `.sker.yaml` 中配置 `extends`（订阅只读同步） | `sker rule template import --from`（导入本地定制） |
| :--- | :--- | :--- |
| **所有权** | 由安全/平台团队集中治理 | 由业务仓库本地拥有并可二次修改 |
| **可变性** | 只读同步；组织级 `BLOCK` 红线不可在本地削弱 | 落地到 `.sker/rules/`，可按业务需求自由调整 |
| **更新机制** | 通过 `sker sync` / `sker compile --update-lock` 同步 | 一次性导入；后续可通过 `--on-conflict skip\|rename\|overwrite` 重导 |
| **适用场景** | 组织强制基线与安全红线 | 起步模板、团队级定制规则或外部 Playbook 借鉴 |

### 从本地目录或远端 HTTPS 归档导入
```bash
# 从本地 Playbook 目录预览或导入指定包（或使用 all 导入全部）
sker rule template import all --from ../org-playbook --dry-run
sker rule template import go --from ../org-playbook --only go.no-http-default-get

# 从远端 HTTPS 归档导入（复用 RemoteSyncer rustls 证书校验与安全解包）
sker rule template import all --from https://playbooks.example.com/baseline.tar.gz
```

---

## 4. 社区与企业共享 Playbook 规范

一个可共享的 Sker Playbook 仓库或 `.tar.gz` 归档需包含：
- `.sker/sker.yaml`（`schema_version: sker.playbook/v1`），声明导出的规则文件列表；
- `.sker/rules/*.yaml`（`schema_version: sker.entry/v1`）；
- `.sker/fixtures/**`（每条确定性规则必须附带正例与反例 fixtures）。

发布前使用以下命令验证完整性：
```bash
sker compile --repo .
sker doctor --repo .
```

---

## 5. 原生分发渠道

以下各生态渠道分发的是同一份 `v0.3.0` 二进制。npm 与 PyPI 产物均由同版本 GitHub Release 归档打包，二进制与发布 `sha256.sum` 完全一致。

### Node.js：零脚本 npm 包
```bash
npm install --save-dev @ai-timer/sker
npx --no-install sker check
```
`@ai-timer/sker` 通过 `optionalDependencies` 解析匹配的平台子包——`darwin-arm64`、`darwin-x64`、`linux-x64-musl`、`linux-arm64-musl`、`win32-x64`——且**不含 `postinstall` 等任何安装期生命周期脚本**，`npm install --ignore-scripts` 下开箱即用。JS 入口完整透传参数、标准流与退出码；未覆盖的平台会给出清晰可读的提示，并指向 `cargo binstall` 或 Release 归档。

### Python：预编译二进制 Wheel
```bash
pip install sker-cli
uvx --from sker-cli sker --version
```
PyPI 分发包名固定为 `sker-cli`，安装后暴露 `sker` 命令；无需 Rust 工具链与 C 编译器，运行时也不下载任何内容。

### pre-commit
```yaml
repos:
  - repo: https://github.com/ai-timer/sker
    rev: v0.3.0
    hooks:
      - id: sker-check
      - id: sker-compile-check
```

### Rust：cargo-binstall
```bash
cargo binstall --git https://github.com/ai-timer/sker sker
```
`[package.metadata.binstall]` 精确映射 `cargo-dist` 发布归档（Unix 为 `sker-<target>.tar.xz`，Windows 为 `sker-<target>.zip`），安装时直接下载经校验的归档而非源码编译。

### mise：团队统一版本锁定
```toml
# .mise.toml
[tools]
"ubi:ai-timer/sker" = "0.3.0"
```
```bash
mise install
sker --version
```
为全团队锁定精确 CLI 版本，并与仓库的 `min_version` / `.sker-version` 声明协同工作。

### 便携 Wrapper（完全免安装）
```bash
sker init --wrapper
.sker/bin/skerw check
```
`.sker/bin/skerw`（POSIX `sh`）与 `.sker/bin/skerw.cmd`（Windows）按 `./node_modules/.bin/sker` → `PATH` `sker` → `~/.sker/cache/bin/vX.Y.Z/` 顺序解析，缺失时下载并校验锁定版本的 SHA-256，无可用来源时默认严格阻断。详见 [Agent 深度集成](agent-integration.md)。
