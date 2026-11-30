#!/usr/bin/env python3
"""Generate and sign the two my-note iOS Shortcuts on macOS using `/usr/bin/shortcuts sign`.

Outputs (gitignored under `deploy/ios-shortcuts/dist/` because signed `.shortcut`
bundles embed the local signer's Apple ID certificate chain):
  1. 发送到 MyNote.shortcut       — Share Sheet (Text / URLs / Images, zero paste prompt)
  2. 推送剪贴板到 MyNote.shortcut — Action Button / Control Center / Back Tap
"""

from __future__ import annotations

import argparse
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

OBJECT_REPLACEMENT_CHAR = "\ufffc"
SCRIPTABLE_ACTION_ID = "dk.simonbs.Scriptable.ParameterizedRunScriptIntent"
SCRIPT_NAME = "mynote-clip-push"

# Complete, exact singular type names across all 44 Apple locales from
# `/System/Library/PrivateFrameworks/ContentKit.framework/Versions/A/Resources/Localizable.loctable`
# for `Image (singular)`, `Photo media (singular)`, `Photo (singular)`, and `Photos app media (singular)`.
CONTENTKIT_IMAGE_SINGULAR_TYPES: tuple[str, ...] = (
    "Afbeelding",
    "Bild",
    "Bilde",
    "Bildemedia",
    "Bildmedier",
    "Billede",
    "Contenido de foto",
    "Contenido de la app Fotos",
    "Contenido fotográfico",
    "Contenu multimédia de l’app Photos",
    "Contenu multimédia de l’app\xa0Photos",
    "Contenu photographique",
    "Conteúdo de foto",
    "Conteúdo do app Fotos",
    "Conteúdo multimédia da aplicação Fotografias",
    "Contingut de l’app Fotos",
    "Contingut fotogràfic",
    "Conținut foto",
    "Conținut multimedia aplicația Poze",
    "Elemento multimediale dell’app Foto",
    "Fichier multimédia photo",
    "Fotka",
    "Foto",
    "Fotografia",
    "Fotografická média",
    "Fotografické médiá",
    "Fotografija",
    "Fotografska predstavnostna vsebina",
    "Fotografski medij",
    "Fotomedia",
    "Fotomedie",
    "Fotomedien",
    "Fotoğraf",
    "Fotoğraf Ortamı",
    "Fotoğraflar Uygulaması Ortamı",
    "Fotó",
    "Fotók appban lévő médiaelem",
    "Fotómédia",
    "Gambar",
    "Görüntü",
    "Hình ảnh",
    "Image",
    "Imagem",
    "Imagen",
    "Imagine",
    "Imatge",
    "Imej",
    "Immagine",
    "Kuva",
    "Kuvamedia",
    "Kuvat-apin media",
    "Kép",
    "Media App Foto",
    "Media Foto",
    "Media foto",
    "Media fra Bilder-app",
    "Media uit Foto's-app",
    "Medie i appen Fotos",
    "Medien der App „Fotos“",
    "Medier från appen Bilder",
    "Mediji aplikacije Foto",
    "Mediálny súbor apky Fotky",
    "Multimedia (zdjęcie)",
    "Multimedia aplikacji Zdjęcia",
    "Média aplikace Fotky",
    "Obrazek",
    "Obrázek",
    "Obrázok",
    "Photo",
    "Photo Media",
    "Photos App Media",
    "Phương tiện ảnh",
    "Phương tiện ứng dụng Ảnh",
    "Poză",
    "Predstavnostna vsebina aplikacije Fotografije",
    "Slika",
    "Suporte fotográfico",
    "Zdjęcie",
    "Εικόνα",
    "Πολυμέσα Φωτογραφιών",
    "Πολυμέσα εφαρμογής «Φωτογραφίες»",
    "Φωτογραφία",
    "Зображення",
    "Изображение",
    "Медиафайл приложения «Фото»",
    "Медиафайл фото",
    "Медіафайл програми «Фотографії»",
    "Медіафайл фото",
    "Фото",
    "מדיה של היישום ״תמונות״",
    "מדיית תמונה",
    "תמונה",
    "صورة",
    "وسائط الصور",
    "وسائط تطبيق الصور",
    "इमेज",
    "तस्वीर",
    "तस्वीर ऐप मीडिया",
    "तस्वीर मीडिया",
    "ภาพ",
    "รูปภาพ",
    "สื่อรูปภาพ",
    "สื่อในแอปรูปภาพ",
    "Ảnh",
    "「相片」App媒體",
    "写真",
    "写真アプリメディア",
    "写真メディア",
    "图像",
    "影像",
    "照片",
    "照片App媒体",
    "照片App媒體",
    "照片媒体",
    "照片媒體",
    "画像",
    "相片",
    "相片媒體",
    "사진",
    "사진 미디어",
    "사진 앱 미디어",
    "이미지",
)

item_alt = "|".join(re.escape(x) for x in sorted(CONTENTKIT_IMAGE_SINGULAR_TYPES, key=len, reverse=True))
CONTENTKIT_IMAGE_TYPE_PATTERN = rf"^(?:{item_alt})(?:\r?\n(?:{item_alt}))*$"


def new_uuid() -> str:
    return str(uuid.uuid4()).upper()


def action_output_attachment(output_name: str, output_uuid: str) -> dict:
    return {
        "Value": {
            "OutputName": output_name,
            "OutputUUID": output_uuid,
            "Type": "ActionOutput",
        },
        "WFSerializationType": "WFTextTokenAttachment",
    }


def shortcut_input_attachment() -> dict:
    return {
        "Value": {
            "Type": "ExtensionInput",
        },
        "WFSerializationType": "WFTextTokenAttachment",
    }


def text_token_from_attachment(attachment: dict) -> dict:
    return {
        "Value": {
            "attachmentsByRange": {
                "{0, 1}": dict(attachment["Value"]),
            },
            "string": OBJECT_REPLACEMENT_CHAR,
        },
        "WFSerializationType": "WFTextTokenString",
    }


def text_token_from_action_output(output_name: str, output_uuid: str) -> dict:
    return text_token_from_attachment(action_output_attachment(output_name, output_uuid))


def build_send_actions(source_attachment: dict) -> list[dict]:
    uuid_item_type = new_uuid()
    uuid_match_img = new_uuid()
    uuid_group = new_uuid()
    uuid_resize = new_uuid()
    uuid_convert = new_uuid()
    uuid_run_img = new_uuid()
    uuid_run_txt = new_uuid()
    uuid_endif = new_uuid()
    uuid_notify = new_uuid()

    return [
        # 1. Inspect native WFContentItem type directly without Content Graph coercion or URL fetch
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.getitemtype",
            "WFWorkflowActionParameters": {
                "UUID": uuid_item_type,
                "WFInput": source_attachment,
            },
        },
        # 2. Match localized ContentKit singular image/photo types across all 44 Apple locales
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.text.match",
            "WFWorkflowActionParameters": {
                "UUID": uuid_match_img,
                "WFMatchTextCaseSensitive": False,
                "WFMatchTextPattern": CONTENTKIT_IMAGE_TYPE_PATTERN,
                "text": text_token_from_action_output("Type", uuid_item_type),
            },
        },
        # 3. If Matches "Has Any Value" (WFCondition = 100)
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.conditional",
            "WFWorkflowActionParameters": {
                "GroupingIdentifier": uuid_group,
                "WFCondition": 100,
                "WFControlFlowMode": 0,
                "WFInput": {
                    "Type": "Variable",
                    "Variable": action_output_attachment("Matches", uuid_match_img),
                },
            },
        },
        # 3a. Resize Image: Longest Edge <= 1920 px
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.image.resize",
            "WFWorkflowActionParameters": {
                "UUID": uuid_resize,
                "WFImage": source_attachment,
                "WFImageResizeKey": "Longest Edge",
                "WFImageResizeLength": "1920",
            },
        },
        # 3b. Convert Image: JPEG (80%, strip location/EXIF metadata, converts HEIC -> JPEG)
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.image.convert",
            "WFWorkflowActionParameters": {
                "UUID": uuid_convert,
                "WFImageCompressionQuality": 0.8,
                "WFImageFormat": "JPEG",
                "WFImagePreserveMetadata": False,
                "WFInput": action_output_attachment("Resized Image", uuid_resize),
            },
        },
        # 3c. Scriptable: Run `mynote-clip-push` silently with Converted Image
        {
            "WFWorkflowActionIdentifier": SCRIPTABLE_ACTION_ID,
            "WFWorkflowActionParameters": {
                "ShowWhenRun": False,
                "UUID": uuid_run_img,
                "fileName": SCRIPT_NAME,
                "parameter": action_output_attachment("Converted Image", uuid_convert),
                "runInApp": False,
            },
        },
        # 4. Otherwise (Text / Rich Text / URL / non-image)
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.conditional",
            "WFWorkflowActionParameters": {
                "GroupingIdentifier": uuid_group,
                "WFControlFlowMode": 1,
            },
        },
        # 4a. Scriptable: Wrap input in WFTextTokenString so Rich Text / URLs pass as UTF-8 text instead of .rtf files
        {
            "WFWorkflowActionIdentifier": SCRIPTABLE_ACTION_ID,
            "WFWorkflowActionParameters": {
                "ShowWhenRun": False,
                "UUID": uuid_run_txt,
                "fileName": SCRIPT_NAME,
                "parameter": text_token_from_attachment(source_attachment),
                "runInApp": False,
            },
        },
        # 5. End If
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.conditional",
            "WFWorkflowActionParameters": {
                "GroupingIdentifier": uuid_group,
                "UUID": uuid_endif,
                "WFControlFlowMode": 2,
            },
        },
        # 6. Show quiet banner notification with Scriptable output summary
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.notification",
            "WFWorkflowActionParameters": {
                "UUID": uuid_notify,
                "WFNotificationActionBody": text_token_from_action_output("If Result", uuid_endif),
                "WFNotificationActionSound": False,
                "WFNotificationActionTitle": "MyNote 剪贴板",
            },
        },
    ]


def build_share_sheet_shortcut() -> dict:
    return {
        "WFWorkflowActions": build_send_actions(shortcut_input_attachment()),
        "WFWorkflowClientVersion": "2302.0.4",
        "WFWorkflowHasOutputFallback": False,
        "WFWorkflowHasShortcutInputVariables": True,
        "WFWorkflowIcon": {
            "WFWorkflowIconGlyphNumber": 59771,
            "WFWorkflowIconStartColor": 463140863,  # blue
        },
        "WFWorkflowImportQuestions": [],
        "WFWorkflowInputContentItemClasses": [
            "WFStringContentItem",
            "WFURLContentItem",
            "WFRichTextContentItem",
            "WFImageContentItem",
            "WFPhotoMediaContentItem",
            "WFGenericFileContentItem",
        ],
        "WFWorkflowMinimumClientVersion": 900,
        "WFWorkflowMinimumClientVersionString": "900",
        "WFWorkflowOutputContentItemClasses": [],
        "WFWorkflowTypes": [
            "ActionExtension",
            "WFWorkflowTypeShowInSearch",
        ],
    }


def build_clipboard_button_shortcut() -> dict:
    uuid_clip = new_uuid()
    actions = [
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.getclipboard",
            "WFWorkflowActionParameters": {
                "UUID": uuid_clip,
            },
        },
        *build_send_actions(action_output_attachment("Clipboard", uuid_clip)),
    ]
    return {
        "WFWorkflowActions": actions,
        "WFWorkflowClientVersion": "2302.0.4",
        "WFWorkflowHasOutputFallback": False,
        "WFWorkflowHasShortcutInputVariables": False,
        "WFWorkflowIcon": {
            "WFWorkflowIconGlyphNumber": 59771,
            "WFWorkflowIconStartColor": 431817727,  # teal
        },
        "WFWorkflowImportQuestions": [],
        "WFWorkflowInputContentItemClasses": [
            "WFStringContentItem",
            "WFURLContentItem",
            "WFImageContentItem",
        ],
        "WFWorkflowMinimumClientVersion": 900,
        "WFWorkflowMinimumClientVersionString": "900",
        "WFWorkflowOutputContentItemClasses": [],
        "WFWorkflowTypes": [
            "NCWidget",
            "Watch",
            "WFWorkflowTypeShowInSearch",
        ],
    }


def sign_shortcut(unsigned_plist: Path, signed_output: Path, mode: str) -> None:
    shortcuts_bin = shutil.which("shortcuts")
    if not shortcuts_bin:
        raise RuntimeError("macOS `/usr/bin/shortcuts` CLI is required to sign `.shortcut` files.")
    # `shortcuts sign` delegates to a sandboxed XPC service that cannot write directly
    # to external volumes (e.g. `/Volumes/...`), so sign into `unsigned_plist.parent` first.
    staged_signed = unsigned_plist.parent / f"signed-{signed_output.name}"
    subprocess.run(
        [
            shortcuts_bin,
            "sign",
            "--mode",
            mode,
            "--input",
            str(unsigned_plist),
            "--output",
            str(staged_signed),
        ],
        check=True,
    )
    shutil.copy2(staged_signed, signed_output)
    signed_output.chmod(0o644)


def main() -> int:
    parser = argparse.ArgumentParser(description="Build and sign my-note iOS Shortcuts on macOS.")
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path(__file__).resolve().parent / "dist",
        help="Output directory for generated files (default: deploy/ios-shortcuts/dist)",
    )
    parser.add_argument(
        "--mode",
        choices=["anyone", "people-who-know-me"],
        default="anyone",
        help="Apple signing mode passed to `shortcuts sign` (default: anyone)",
    )
    parser.add_argument(
        "--unsigned-only",
        action="store_true",
        help="Write unsigned binary .plist files (`unsigned-<name>.plist`) without calling `/usr/bin/shortcuts sign`",
    )
    args = parser.parse_args()

    out_dir: Path = args.out_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    targets = [
        ("发送到 MyNote.shortcut", build_share_sheet_shortcut()),
        ("推送剪贴板到 MyNote.shortcut", build_clipboard_button_shortcut()),
    ]

    if args.unsigned_only:
        for filename, payload in targets:
            unsigned_out = out_dir / f"unsigned-{Path(filename).stem}.plist"
            with unsigned_out.open("wb") as fh:
                plistlib.dump(payload, fh, fmt=plistlib.FMT_BINARY, sort_keys=True)
            unsigned_out.chmod(0o644)
            size = unsigned_out.stat().st_size
            print(f"Unsigned: {unsigned_out} ({size} bytes)")
        return 0

    with tempfile.TemporaryDirectory(prefix="mynote-shortcuts-") as tmp:
        tmp_dir = Path(tmp)
        for filename, payload in targets:
            unsigned_path = tmp_dir / f"unsigned-{filename}"
            with unsigned_path.open("wb") as fh:
                plistlib.dump(payload, fh, fmt=plistlib.FMT_BINARY, sort_keys=True)
            signed_path = out_dir / filename
            sign_shortcut(unsigned_path, signed_path, args.mode)
            size = signed_path.stat().st_size
            print(f"Signed: {signed_path} ({size} bytes)")

    return 0


if __name__ == "__main__":
    sys.exit(main())
