# 17. Unified OTA Architecture

> **Статус:** целевая архитектура (спроектирована 2026-07-19, в реализации).
> Связанный план реализации: [`plans/2026-07-19-unified-ota-and-release.md`](../plans/2026-07-19-unified-ota-and-release.md).
> Этот документ — source of truth для OTA-модели Voboost. При расхождении с другими документами
> (включая `voboost/openspec/changes/ota-client/design.md`) приоритет у настоящего.

## 1. Назначение

Единая модель доставки и обновления программного обеспечения Voboost на головное устройство
автомобиля Voyah, удовлетворяющая трём жёстким требованиям:

1. **Одним заходом.** Обновление скачивается, проверяется и применяется за одну пользовательскую
   сессию — без многошаговых «скачать APK → поставить → скачать ресурсы → поставить ресурсы →
   перезагрузка».
2. **Без перезагрузки машины (где возможно).** Agents обновляются в runtime. Перезагрузка
   требуется только для замены ELF daemon'а (init-restart, не `reboot`).
3. **Минимум артефактов в манифесте.** Ровно 2 APK в OTA-манифесте — `app` и `inject`.

## 2. Компоненты системы

```
voboost-script   →  Frida-агенты (*.js) + подписанный agents-манифест
voboost (app)    →  Android-приложение: UI + config + agents как carrier assets
voboost-inject   →  root-daemon (Vala + frida-core): верифицирует и инжектит агентов
voboost-install  →  десктоп-установщик + источник OTA-манифеста версий
```

| Компонент | Формат поставки | Как обновляется |
|---|---|---|
| `voboost.apk` (app) | Android APK (подписан `key-app` .jks) | сам себя через `PackageInstaller` |
| `voboost-inject` (daemon) | ELF + appended ed25519 sig (подписан `key-root`) | self-replace: app стадии → daemon верифицирует → rename + init-restart |
| agents (*.js) | **внутри app APK** как `assets/agents/` | новым app-APK: app extract'ит в staging → daemon забирает |
| OTA-манифест | JSON на GitHub raw (подписан `key-ota`) | обновляется в `voboost-install` через `publish-release.sh` |

## 3. Трёхуровневая модель ключей

Имена отражают **уровень привилегий при компрометации** (сверху — страшнее):

| Ключ | Тип | Подписывает | Верифицирует | Защита |
|---|---|---|---|---|
| **key-app** | RSA/X.509 (.jks) | `voboost.apk` (Android signing) | Android `PackageInstaller` | отдельный мир (Android APK signing) |
| **key-ota** | ed25519 | OTA-манифест версий (`releases/manifest.json`) | app (asset) + installer (вшит) | позволяет указать «какая версия свежая»; не позволяет подменить байты (sha256 в манифесте + sig) |
| **key-root** | ed25519 | ELF daemon + agents-манифест | daemon (`EMBEDDED_PUBKEY` вшит в ELF) | **самый критичный**: компрометация = исполнение произвольного кода в системных процессах машины |

**Принцип изоляции:** компрометация одного ключа не даёт контроля над другими зонами.
- key-ota скомпрометирован → нельзя подделать агентов (daemon верит key-root)
- key-root скомпрометирован → нельзя заставить клиентов скачать атаку (они верят key-ota для выбора версии)

**Где хранятся приватники:**
- В коде **только публичники** (`key-ota-public.pem`, `key-root-public.pem`, .jks pubkey).
- Приватники — **только** в CI-секретах GitHub (`KEY_OTA_PRIVATE`, `KEY_ROOT_PRIVATE`, `KEYSTORE_PASSWORD`)
  и/или на машине релиз-инженера.
- Приватник **никогда** не попадает в бинарник, APK или на устройство. `EMBEDDED_PUBKEY` в daemon —
  это 32 байта **публичного** ключа (см. `voboost-inject/src/meson.build:74-85`).

## 4. Физическая структура

### 4.1. В app APK (`voboost.apk`)

```
assets/
├── config/
│   ├── key-ota-public.pem            ← для верификации OTA-манифеста
│   └── config.yaml
└── agents/                           ← carrier assets
    ├── agents-manifest.json          ← от voboost-script, подписан key-root
    ├── agents-manifest.json.sig
    ├── launcher-allapps.js
    ├── keyboard-ru.js
    └── ... (16 файлов)
```

### 4.2. inject — один ELF-файл с appended signature

```
voboost-inject (один файл, ~15 МБ)
├── ELF-часть (исполняемая, как сегодня)
└── trailing signature block:
    ├── MAGIC      "VOBSIG1"   (8 байт, ASCII)
    ├── SIG_OFFSET             (8 байт, LE uint64) — смещение конца ELF-части
    ├── SIGNATURE              (64 байта ed25519) — подпись над байтами [0 .. SIG_OFFSET)
    └── (padding до выравнивания 16 байт)
```

Ядро Linux/Android грузит ELF по заголовку; trailing bytes игнорируются при исполнении, но daemon
при self-update читает их и верифицирует. Это устраняет ZIP-контейнер (в котором раньше ехало 3
файла: ELF + agents-манифест + .sig) — теперь agents-манифест живёт в app APK рядом с самими
agents, где ему логически место.

### 4.3. На устройстве

```
/data/data/ru.voboost/              ← app-zone (владелец: app UID, без root)
├── inject.json                     ← план (app пишет, daemon читает)
├── inject-status.json              ← статус (daemon пишет, app читает)
├── logs/
└── staging/                        ← мирочитаемый (chmod 755), граница доверия
    ├── voboost-inject              ← staged ELF (для daemon self-update)
    ├── voboost-inject-update-ready ← single-use маркер
    ├── agents/                     ← извлечено app'ом из APK
    │   └── *.js
    ├── agents-manifest.json        ← извлечён app'ом
    ├── agents-manifest.json.sig
    └── agents-update-ready         ← single-use маркер

/data/voboost/                      ← root-zone (root:root, 0700)
├── voboost-inject                  ← активный daemon ELF
├── voboost-inject.prev             ← rollback
├── voboost-inject-manifest.json    ← активный core-манифест daemon'a
├── voboost-inject-manifest.json.prev
├── voboost-inject-manifest.sig
├── agents/                         ← пишется daemon'ом (chmod 600 на файлы)
│   └── *.js
└── run/
    └── voboost-inject-switch-pending  ← маркер после self-replace
```

## 5. Контракт имён (фиксация)

Прежние имена с безликим `core` / `manifest.json` заменены на явные `voboost-inject-*`, чтобы
файловая структура была самодокументируемой и файлы одного компонента лежали рядом.

| Прежнее | Новое | Зона |
|---|---|---|
| `core-update-ready` | `voboost-inject-update-ready` | staging |
| `core-switch-pending` | `voboost-inject-switch-pending` | root-zone/run |
| `manifest.json` (daemon) | `voboost-inject-manifest.json` | root-zone |
| `manifest.json.prev` | `voboost-inject-manifest.json.prev` | root-zone |
| `manifest.sig` / `.prev` | `voboost-inject-manifest.sig` / `.prev` | root-zone |
| `voboost-inject.apk` (ZIP) | `voboost-inject` (ELF + sig) | staging + релиз |
| `channel: "core"` в манифесте | `channel: "inject"` | release-manifest внутри ELF stage |
| Константы Vala `CORE_*` | `INJECT_*` | daemon код |
| `CoreApplyOutcome` | `InjectApplyOutcome` | daemon код |
| `apply_core_apk_update` | `apply_inject_update` | daemon код |
| `core_update_ready` (signal) | `inject_update_ready` | daemon код |
| `CORE_APK_NAME` / `CORE_UPDATE_READY_MARKER` (Kotlin) | `INJECT_FILE_NAME` / `INJECT_UPDATE_READY_MARKER` | app код |

## 6. Модель доверия (trust model)

```
                    ┌─────────────────────────────────────────────┐
   key-ota  ──верифицирует──►  OTA-манифест версий                 │
                    │           (app + installer проверяют)        │
                    │                                              │
                    │  указывает: какая версия app/inject свежая   │
                    │  содержит: sha256 + size обоих артефактов    │
                    └─────────────────────────────────────────────┘
                                       │
                                       ▼ (клиент выбирает, что скачать)
                    ┌─────────────────────────────────────────────┐
   key-app  ──верифицирует──►  voboost.apk (Android signature)    │
                    │           (PackageInstaller проверяет)       │
                    └─────────────────────────────────────────────┘
                                       │
                                       ▼ (app установлен, запускается)
                    ┌─────────────────────────────────────────────┐
   key-root ──верифицирует──►  voboost-inject (ELF appended-sig)   │
                    │           agents-manifest.json + .sig         │
                    │           (daemon проверяет своим PUBKEY)    │
                    │                                              │
                    │  daemon = единственный, кто доверяет key-root│
                    │  app никогда не видит key-root приватник     │
                    └─────────────────────────────────────────────┘
```

**Доверие не транзитивно:** тот, кто может выпустить OTA-манифест (key-ota), **не может** подделать
исполняемый код daemon'а или агентов (для этого нужен key-root). Это базовый принцип защиты от
«компрометации CI».

## 7. Поток обновления (первичная установка и OTA — единообразны)

### 7.1. Обновление app APK (несёт в себе новых agents)

```
[1] Новый voboost.apk установлен (adb install или OTA self-update)
         │
         ▼
[2] App запускается, ScriptExtractor.extractIfChanged():
    • прочитать assets/agents/agents-manifest.json
    • если версия новее lastExtractedVersion:
        - скопировать .js файлы  → staging/agents/
        - скопировать manifest + .sig → staging/
        - создать staging/agents-update-ready (atomic, последним)
         │
         ▼
[3] Daemon AppZoneWatcher ловит staging/agents-update-ready:
    • прочитать staging/agents-manifest.json + .sig
    • ed25519 verify против EMBEDDED_PUBKEY (key-root)
    • для каждого entry: прочитать staging/agents/<file>, сверить sha256
    • atomic copy → /data/voboost/agents/<file> (chmod 600)
    • atomic swap /data/voboost/agents-manifest.{json,sig} (+.prev rollback)
    • удалить staging/agents-update-ready (single-use)
         │
         ▼
[4] Supervisor перезагружает план → новые агенты загружены в frida
    (без перезагрузки машины)
```

### 7.2. Обновление daemon (inject ELF)

```
[1] OtaClient видит inject-вновь > установленной, скачивает, sha256-verify
    stages → /data/data/ru.voboost/staging/voboost-inject
    создаёт staging/voboost-inject-update-ready
         │
         ▼
[2] Daemon AppZoneWatcher ловит voboost-inject-update-ready:
    • прочитать staging/voboost-inject
    • verify_appended_sig(staging/voboost-inject, EMBEDDED_PUBKEY) → key-root
    • preserve_previous_binary: rename активного → voboost-inject.prev
    • install: atomic write нового → voboost-inject (fchmod 0755, fsync)
    • создать /data/voboost/run/voboost-inject-switch-pending (rollback marker)
    • удалить staging/voboost-inject-update-ready
         │
         ▼
[3] Daemon шлёт себе SIGTERM → clean teardown:
    • detach frida-сессий, resume pending spawns, отпустить pidfile
    • loop.quit() → процесс завершается
         │
         ▼
[4] init видит, что oneshot-сервис voboost-inject завершился
    → ctl.start voboost-inject (или эквивалент) запускает новый ELF
         │
         ▼
[5] Новый daemon стартует:
    • проверяет voboost-inject-switch-pending → clear + remove .prev (confirm)
    • если стартовал degraded → rollback к .prev + повторный self-shutdown
```

**Перезагрузки машины нет.** init-restart заменяет её. Это удовлетворяет требованию «без reboot».

## 8. Установщик `voboost-install`

### 8.1. Принцип

Установщик **не трогает agents**. Он только ставит 2 файла и init-хук, после чего OTA-механизм
замыкается: app сам extract'ит agents, daemon сам забирает их из staging.

### 8.2. CLI

```bash
# Режим A: качает сам из манифеста (рекомендуется для большинства)
voboost-install --install                       # latest версии
voboost-install --install --version 1.0.0-beta2 # конкретная версия

# Режим B: локальные файлы (air-gap / офлайн)
voboost-install --install --file-app <path> --file-inject <path>

# Прочие headless-режимы (без изменений)
voboost-install --restore                       # восстановить init-хук после OTA машины
voboost-install --uninstall                     # полный teardown
```

**Удалены:** `--agents-dir`, `--manifest`, `--manifest-sig`, `--release-key`, `--daemon-bin`.

### 8.3. Шаги install (минимум)

1. Получить 2 файла (скачать из манифеста по `--version` или из `--file-app`/`--file-inject`)
2. Проверить SHA256 (для скачанных)
3. `adb install voboost.apk`
4. `adb push voboost-inject /data/data/ru.voboost/staging/voboost-inject` + маркер
5. Push init-хук в `/system/etc/init/voboost.rc`
6. App при первом запуске сам extract'нёт agents → daemon заберёт

### 8.4. Почему установщик больше не «особый случай»

Раньше install пушал 16 agents-файлов + manifest + sig + daemon ELF вручную. Это дублировало
OTA-логику и делало install «магическим». Теперь install и OTA используют **тот же контракт**:
staging + маркеры. Разница лишь в источнике файла (adb push vs HTTPS download).

## 9. Релизный pipeline

### 9.1. Версионирование

Каждый репозиторий независим, тегируется отдельно:
- `voboost-script` — `v1.0.0-beta2` (agents)
- `voboost` (app) — `v1.0.0-beta2` (двигается синхронно с script, т.к. включает его как assets)
- `voboost-inject` — `v1.0.0-beta1` (отдельная версия, меняется редко)

OTA-манифест перечисляет **ровно 2 записи**: `app` (версия app) и `inject` (версия inject).
Версия agents = версия app (agents внутри APK).

### 9.2. Поток релиза

```
voboost-script (tag v1.0.0-beta2)
  npm ci && npm run build           → build/*.js + agents-manifest.json
  openssl sign key-root             → agents-manifest.json.sig
  gh release create v* --upload agents-bundle-*.tar.gz

voboost app (tag v1.0.0-beta2)
  скачать agents-bundle из voboost-script release
  ./gradlew build (Copy: agents → assets/agents/)
  R8 + shrink + excludes            ← шаг 9 apk-size
  sign APK key-app (.jks)
  gh release create v* --upload voboost-*.apk

voboost-inject (tag v1.0.0-beta1, редко)
  make build-android
  make sign-elf (openssl sign + append)
  gh release create v* --upload voboost-inject

voboost-install (publish-ota job, workflow_dispatch)
  gh release download: SHA256 + size обоих артефактов
  scripts/publish-release.sh --component app    --version X --sha Y --url Z
  scripts/publish-release.sh --component inject --version X --sha Y --url Z
  sign OTA-манифест key-ota
  commit + push main
```

### 9.3. На устройстве (после пинга манифеста)

```
OtaClient (в app) периодически:
  • fetch OTA-манифест + verify key-ota
  • если app-версия новее → скачать + sha256 + PackageInstaller
  • если inject-версия новее → скачать + sha256 + staging + маркер
  → app extract'ит agents → daemon забирает → план перезагружается
```

CDN-кеш GitHub raw — ~5 мин. После commit в `main` клиенты видят обновление в течение этого окна.

## 10. Обратная совместимость и миграция

На переходный период daemon поддерживает **оба** формата inject:
- новый: один ELF с appended-sig
- старый: ZIP с 3 entry (для устройств, где ещё стоит предыдущая версия daemon'а)

Как только минимальная поддерживаемая версия daemon'а в поле научится читать appended-sig, ZIP-форма
объявляется deprecated и убирается.

## 11. Что явно НЕ поддерживается

| Антипаттерн | Почему |
|---|---|
| Третий канал в манифесте для agents | нарушает «2 APK», не нужно — agents едут в app APK |
| Частичные/incremental обновления (per-file diff) | сложность,iale потенциальные race; APK-level проще и достаточно |
| Несколько подписей одного файла | избыточно; key-ota для версии, key-root для кода — разделение достаточное |
| Daemon как настоящий Android APK | невозможен: Android sandbox запрещает ptrace/frida-injection в чужие процессы |
| Вшивание приватника в бинарник | асимметричная криптография: приватник — секрет, публичник — не секрет; в daemon вшит только публичник |
| Вшивание .sig в ELF «по обычным правилам» | парадокс самореференции: подпись не может подписывать сама себя; решается appended-sig (trailing bytes вне ELF header) |

## 12. Ссылки на код

| Элемент | Путь |
|---|---|
| OTA-манифест | `voboost-install/releases/manifest.json` |
| Подпись OTA-манифеста | `voboost-install/scripts/publish-release.sh:146` |
| Installer CLI headless | `voboost-install/src-tauri/src/lib.rs`, `cli_runner.rs` |
| App OTA-клиент | `voboost/src/main/java/ru/voboost/ota/OtaClient.kt` |
| App APK stager | `voboost/src/main/java/ru/voboost/ota/ApkStager.kt` |
| App ScriptExtractor (новое) | `voboost/src/main/java/ru/voboost/ota/ScriptExtractor.kt` |
| Daemon self-update | `voboost-inject/src/ota.vala` (`apply_inject_update`) |
| Daemon staging watcher | `voboost-inject/src/app_zone_watcher.vala` |
| Daemon agent loader | `voboost-inject/src/frida_controller.vala:411` |
| EMBEDDED_PUBKEY генерация | `voboost-inject/src/meson.build:74-85` |
| Init-хук контракт | `voboost-install/src-tauri/src/commands/cli_runner.rs:25-38` |
| Trust model spec | `voboost-inject/openspec/specs/trust-verification/spec.md` |

## 13. История решений (почему так)

Краткая летопись ключевых развилок сессии проектирования 2026-07-19:

- **Почему agents в app APK, а не отдельным каналом?** Фича = скрипт + UI, меняются вместе; один
  APK = одно обновление; требование «2 APK в манифесте» не нарушается.
- **Почему app извлекает в staging, а не пишет прямо в root-zone?** App не имеет root; root-zone
  `0700 root:root`. Staging — мирочитаемый, естественная граница доверия, уже используется для
  daemon self-update.
- **Почему appended-sig вместо ZIP?** Один файл вместо трёх; нет semantic-обманки «.apk» для
  не-APK; устраняет дублирование agents-манифеста (он переезжает к agents в app APK).
- **Почему три ключа, не один?** Изоляция компрометации: key-ota не даёт исполнить код, key-root не
  даёт подсунуть версию. Один ключ = single point of failure.
- **Почему daemon не может быть обычным приложением?** Требует root + ptrace + frida-injection в
  чужие процессы (`com.qinggan.app.launcher`, `vehiclesetting`); Android sandbox это запрещает по
  фундаментальным причинам безопасности платформы.
- **Почему переименование `core` → `inject`?** В коде слово `core` исторически разошлось с
  production-манифестом, где уже `inject`. Устраняет путаницу, делает файловую структуру
  самодокументируемой (`voboost-inject-*` файлы лежат рядом).
