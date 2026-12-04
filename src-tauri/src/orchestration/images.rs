use super::{model::Attachment, store};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

// The limits follow the strictest Agent API: Claude takes at most 100 images of 5MB each in a
// request of 32MB, and the images travel in base64 with the prompt and handoff context.
const COUNT_LIMIT: usize = 100;
const FILE_LIMIT: usize = 5 * 1024 * 1024;
const TOTAL_LIMIT: usize = 23 * 1024 * 1024;
const STORAGE_LIMIT: u64 = (4 * TOTAL_LIMIT.div_ceil(3) + 1024) as u64;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageInput {
    pub(super) mime_type: String,
    pub(super) data: String,
    /// The name the file had on the sender's device, shown beside the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) name: Option<String>,
}

fn validate(images: &[ImageInput]) -> Result<(), String> {
    if images.len() > COUNT_LIMIT {
        return Err("작업 요청에 이미지를 최대 100장 첨부할 수 있습니다.".into());
    }
    let mut total = 0;
    for image in images {
        if image.data.len() > 4 * FILE_LIMIT.div_ceil(3) {
            return Err("이미지 한 장은 5MB 이내여야 합니다.".into());
        }
        let bytes = STANDARD
            .decode(&image.data)
            .map_err(|_| "이미지 데이터를 읽을 수 없습니다.")?;
        if bytes.len() > FILE_LIMIT {
            return Err("이미지 한 장은 5MB 이내여야 합니다.".into());
        }
        total += bytes.len();
        if total > TOTAL_LIMIT {
            return Err("첨부 이미지는 합계 23MB 이내여야 합니다.".into());
        }
        let valid = match image.mime_type.as_str() {
            "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
            "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
            _ => false,
        };
        if !valid {
            return Err("PNG, JPEG, WebP 이미지 파일을 첨부하세요.".into());
        }
    }
    Ok(())
}

fn upload_path(directory: &Path, id: Uuid) -> PathBuf {
    directory.join(format!("upload-{id}.bin"))
}

fn display_name(name: Option<&str>) -> Option<String> {
    let name = name?.rsplit(['/', '\\']).next()?;
    let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Keeps each image of a message as its own file so the conversation can show it later.
pub(super) fn keep(directory: &Path, images: &[ImageInput]) -> Result<Vec<Attachment>, String> {
    validate(images)?;
    store::private_dir(directory)?;
    images
        .iter()
        .map(|image| {
            let bytes = STANDARD
                .decode(&image.data)
                .map_err(|_| "이미지 데이터를 읽을 수 없습니다.")?;
            let id = Uuid::new_v4();
            store::atomic_write(&upload_path(directory, id), &bytes)?;
            Ok(Attachment {
                id: id.to_string(),
                mime_type: image.mime_type.clone(),
                name: display_name(image.name.as_deref()),
            })
        })
        .collect()
}

pub(super) fn read_upload(directory: &Path, id: &str) -> Result<(String, Vec<u8>), String> {
    let missing = || "첨부 파일을 찾을 수 없습니다.".to_owned();
    let id = Uuid::parse_str(id).map_err(|_| missing())?;
    let file = upload_path(directory, id);
    if fs::metadata(&file).map_err(|_| missing())?.len() > FILE_LIMIT as u64 {
        return Err(missing());
    }
    let bytes = fs::read(file).map_err(|_| missing())?;
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return Err(missing());
    };
    Ok((mime.into(), bytes))
}

fn path(directory: &Path, id: Uuid) -> PathBuf {
    directory.join(format!("attachments-{id}.json"))
}

pub(super) fn load(directory: &Path, id: Option<Uuid>) -> Result<Vec<ImageInput>, String> {
    let Some(id) = id else { return Ok(Vec::new()) };
    let file = path(directory, id);
    let error = || "이 작업에 저장된 이미지를 읽지 못했습니다.".to_owned();
    if fs::metadata(&file).map_err(|_| error())?.len() > STORAGE_LIMIT {
        return Err(error());
    }
    let input: Vec<ImageInput> =
        serde_json::from_slice(&fs::read(file).map_err(|_| error())?).map_err(|_| error())?;
    validate(&input)?;
    if input.is_empty() {
        return Err(error());
    }
    Ok(input)
}

pub(super) fn remove(directory: &Path, id: Uuid) {
    let _ = fs::remove_file(path(directory, id));
}

pub(super) struct Staged {
    pub id: Uuid,
    file: Option<PathBuf>,
}

impl Staged {
    pub fn save(directory: &Path, input: &[ImageInput]) -> Result<Self, String> {
        validate(input)?;
        let id = Uuid::new_v4();
        let file = path(directory, id);
        store::private_dir(directory)?;
        store::atomic_write(
            &file,
            &serde_json::to_vec(input).map_err(|error| error.to_string())?,
        )?;
        Ok(Self {
            id,
            file: Some(file),
        })
    }

    pub fn commit(mut self) {
        self.file.take();
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(file) = &self.file {
            let _ = fs::remove_file(file);
        }
    }
}
