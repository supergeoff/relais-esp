# Bootloader ESP-IDF de board-esp

Le dossier contient le second étage de démarrage, `bootloader.bin`, compilé depuis ESP-IDF avec le retour arrière et le réveil rapide activés. Le module OTA de `esp-bootloader-esp-idf` ne peut annuler une mise à jour après un plantage qu'avec ce bootloader. Les bootloaders fournis par espflash ne contiennent pas cette option.

## Version d'ESP-IDF

| Élément | Valeur |
|---|---|
| Bootloader ESP32-S3 d'espflash 4.7.0 | ESP-IDF `v6.1-829-g9a97f6c54ec` |
| Image Docker retenue | `docker.io/espressif/idf:v6.1@sha256:81893c71bb5e570088901f21def8684c25cd2a9020281bd01b843a7655edb18c` |

Le plan supposait une version 5.x. Le bootloader d'espflash 4.7.0 porte en réalité la chaîne `v6.1-829-g9a97f6c54ec`, qui désigne un commit situé 829 commits après l'étiquette `v6.1`. Aucune image `espressif/idf` ne porte ce commit exact. Le tag `v6.1`, publié le 2026-08-26, est donc la version de publication la plus proche. Le bootloader obtenu peut donc différer de celui d'espflash par ces 829 commits. La présence de l'option de retour arrière se prouve par le `sdkconfig` de notre compilation, et non par une chaîne du binaire d'espflash, qui n'en contient aucune.

### Comment cette version a été trouvée

La chaîne se lit dans le binaire d'espflash, qui embarque le bootloader :

```sh
ESPF=$(cd .. && mise which espflash)
grep -a -o -E 'v6\.1-[0-9a-z-]+' "$ESPF" | sort | uniq -c
```

Les occurrences `v6.1-829-g9a97f6c54ec` se trouvent juste avant la chaîne `ESP-IDF %s 2nd stage bootloader`, dans les images ESP32-S3 (en-tête `0xE9`, identifiant de puce `0x0009` à l'octet 12).

## Compilation

```sh
bootloader/build.sh
```

Le script utilise `podman` s'il est installé, sinon `docker`. Il crée un projet vide dans un dossier temporaire, copie `sdkconfig.defaults`, lance `idf.py bootloader` dans l'image `espressif/idf:v6.1` figée par son empreinte (voir la section Mise à jour), puis copie `build/bootloader/bootloader.bin` dans ce dossier. Avec docker, qui fait tourner le conteneur en root, le script rend ensuite à l'utilisateur la propriété des fichiers créés. Podman n'a pas besoin de cette étape. Le premier lancement télécharge une image volumineuse.

## Options

`sdkconfig.defaults` ne contient que ces quatre lignes. Le reste reprend les valeurs par défaut d'ESP-IDF.

| Option | Valeur | Rôle |
|---|---|---|
| `CONFIG_IDF_TARGET` | `"esp32s3"` | Cible du bootloader |
| `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE` | `y` | Retour arrière après un plantage |
| `CONFIG_PARTITION_TABLE_OFFSET` | `0x8000` | Adresse de la table de partitions |
| `CONFIG_BOOTLOADER_SKIP_VALIDATE_IN_DEEP_SLEEP` | `y` | Image non revérifiée au réveil du sommeil profond |

La taille de flash du bootloader reste à la valeur par défaut d'ESP-IDF (2 Mo dans l'en-tête). Espflash réécrit le mode, la taille et la fréquence de flash dans l'en-tête lors du flash, si bien que la valeur du fichier n'a pas d'effet sur la carte.

## Réveil du sommeil profond

Sans la quatrième option, le bootloader calcule l'empreinte de toute l'image à chaque réveil, ce qui prend environ 0,8 s. La touche qui réveille le badge ouvre le micro, et cette attente coupait le début de la phrase. La décision est donc de sauter ce contrôle au seul réveil du sommeil profond. Tous les autres démarrages (mise sous tension, redémarrage logiciel, flash par USB, plantage) vérifient l'image comme avant.

Le bootloader note l'adresse de l'image qu'il lance, protégée par un CRC, dans les 16 derniers octets de la mémoire RTC rapide, à `0x600FFFF0`. L'option réserve ces octets (`CONFIG_BOOTLOADER_RESERVE_RTC_MEM`). Le firmware laisse cette mémoire alimentée pendant le sommeil (`keep_rtc_fast_memory`), et le script `rtc_retain.x` arrête la compilation si ses données atteignent ces octets. Si le CRC est faux, le bootloader reprend le démarrage normal.

La console série du bootloader affiche `Fast booting app from partition at offset 0x…` au réveil rapide, et `Fast booting is not successful` quand il revient au démarrage normal. L'USB se reconnecte au réveil, si bien qu'un ordinateur manque en général ces lignes. Le temps `beep` de la ligne `Times` du firmware est alors l'indice le plus simple.

## Vérification

Résultat de la dernière compilation :

| Contrôle | Résultat |
|---|---|
| `strings bootloader/bootloader.bin \| grep -E "v6\.[0-9]"` | `v6.1` |
| Octets d'en-tête | `e9 03 02 1f …`, identifiant de puce `09 00` (ESP32-S3) |
| Taille | 21 680 octets |
| SHA-256 | `3d04d874eb1ae958cf7dd77f95bbea2db4e19be48970e8288dba3279ab0bd084` |

Le fichier `sdkconfig` généré par la compilation contient les quatre options ci-dessus, ainsi que `CONFIG_BOOTLOADER_RESERVE_RTC_MEM=y` et `CONFIG_BOOTLOADER_RESERVE_RTC_SIZE=0x10`.

## Mise à jour

Recompilez le bootloader après toute modification de `sdkconfig.defaults` ou de la version d'ESP-IDF, puis recommittez `bootloader.bin` avec la nouvelle version. La publication ne recompile pas le bootloader.

### Mettre à jour l'empreinte de l'image

`build.sh` lit l'image par son empreinte, et non seulement par son tag : le tag `v6.1` peut être repoussé vers une autre image, alors que l'empreinte désigne toujours le même contenu. L'empreinte retenue est celle de l'index multi-plateforme, c'est-à-dire la valeur que le registre renvoie pour le tag.

Pour la mettre à jour, lisez l'empreinte de l'image tirée localement :

```sh
podman images --digests docker.io/espressif/idf
# ou, avec docker :
docker images --digests espressif/idf
```

La colonne `DIGEST` donne la valeur à reporter dans `idf_digest` de `build.sh` et dans le tableau du début de ce fichier. Pour une seule référence, `podman inspect --format '{{index .RepoDigests 0}}' docker.io/espressif/idf:v6.1` affiche la même valeur. Si l'image n'est pas encore tirée, lancez d'abord `podman pull docker.io/espressif/idf:v6.1` (ou `docker pull`). Une fois l'empreinte changée, recompilez le bootloader et recommittez `bootloader.bin`, comme indiqué plus haut.
