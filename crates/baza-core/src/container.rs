use std::fmt;
use std::io::Read;

use exn::ResultExt;

use crate::bundle::BundleName;
use crate::r#box::BoxName;
use crate::{storage, BazaR, Config, Password};

// cover, container, box, bundle
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub boxes: Vec<BoxName>,
    pub bundle: BundleName,
}

impl fmt::Display for Container {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name())
    }
}

#[derive(Debug, Default, Clone)]
pub struct ContainerBuilder {
    boxes: Vec<BoxName>,
    bundle: Option<BundleName>,
}

impl ContainerBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_from_str(mut self, name: String) -> BazaR<Self> {
        let delimiter = &Config::get().main.box_delimiter;
        let mut parts: Vec<String> = name
            .trim()
            .split(delimiter.as_str())
            .map(str::to_owned)
            .collect();

        let Some(bundle_name) = parts.pop() else {
            return Err(
                crate::error::Error::Message("Failed to parse container name".into()).into(),
            );
        };

        if parts.is_empty() {
            return Err(
                crate::error::Error::Message("Failed to parse container name".into()).into(),
            );
        }

        self.boxes = parts.into_iter().map(BoxName::new).collect();
        self.bundle = Some(BundleName::new(bundle_name));
        Ok(self)
    }

    pub fn build(self) -> Container {
        Container {
            boxes: self.boxes,
            bundle: self.bundle.unwrap_or_default(),
        }
    }
}

impl Container {
    fn builder() -> ContainerBuilder {
        ContainerBuilder::new()
    }

    async fn read(&mut self) -> BazaR<()> {
        let name = self.name();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let content = storage::get_content(&name).await?;
            crate::m(&content, crate::MessageType::Clean);
        }
        #[cfg(target_arch = "wasm32")]
        {
            storage::get_content(&name).await?;
            tracing::debug!("Bundle content loaded");
        }
        Ok(())
    }

    async fn update(self) -> BazaR<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let name = self.name();
            let content = storage::get_optional_content(&name)
                .await?
                .unwrap_or_default();

            let temp = tempfile::NamedTempFile::new()
                .map_err(|e| exn::Exn::new(crate::error::Error::from(e)))?;
            std::fs::write(temp.path(), content)
                .map_err(|e| exn::Exn::new(crate::error::Error::from(e)))?;

            let editor = std::env::var("EDITOR").unwrap_or(String::from("vi"));
            let status = std::process::Command::new(editor)
                .arg(temp.path())
                .status()
                .or_raise(|| crate::error::Error::Message("Failed to launch editor".into()))?;

            if !status.success() {
                exn::bail!(crate::error::Error::Message(format!(
                    "Editor exited with status {}",
                    status
                )));
            }

            let new_content = std::fs::read_to_string(temp.path())
                .map_err(|e| exn::Exn::new(crate::error::Error::from(e)))?;
            storage::save_content(name, new_content).await?;
        }
        Ok(self)
    }

    async fn delete(&mut self) -> BazaR<()> {
        let name = self.name();
        storage::delete_by_name(name).await?;
        Ok(())
    }

    async fn commit(&mut self, data: Option<String>) -> BazaR<()> {
        let name = self.name();
        if let Some(content) = data {
            storage::save_content(name, content).await?;
        }
        Ok(())
    }

    pub fn bundles(&self) -> Vec<String> {
        vec![self.bundle.to_string()]
    }

    fn name(&self) -> String {
        let delimiter = &Config::get().main.box_delimiter;
        self.boxes
            .iter()
            .map(BoxName::as_str)
            .chain(std::iter::once(self.bundle.as_str()))
            .collect::<Vec<_>>()
            .join(delimiter)
    }

    async fn copy_to_clipboard(self, ttl: u64) -> BazaR<()> {
        let name = self.name();
        storage::copy_to_clipboard(name, ttl).await?;
        Ok(())
    }

    async fn print_qr(self) -> BazaR<()> {
        let name = self.name();
        crate::qr::print_qr(name).await?;
        Ok(())
    }
}

pub async fn add(str: String, data: Option<String>) -> BazaR<()> {
    let mut container = Container::builder().create_from_str(str)?.build();
    if let Some(content) = data {
        container.commit(Some(content)).await?;
    } else {
        container.update().await?;
    }
    Ok(())
}

pub async fn generate(str: String) -> BazaR<()> {
    let password = Password::default();
    add(str, Some(password.expose().to_owned())).await
}

pub async fn read(str: String) -> BazaR<()> {
    Container::builder()
        .create_from_str(str)?
        .build()
        .read()
        .await?;
    Ok(())
}

pub async fn print_qr(str: String) -> BazaR<()> {
    Container::builder()
        .create_from_str(str)?
        .build()
        .print_qr()
        .await?;
    Ok(())
}

pub async fn update(str: String) -> BazaR<()> {
    Container::builder()
        .create_from_str(str)?
        .build()
        .update()
        .await?;
    Ok(())
}

pub async fn delete(str: String) -> BazaR<()> {
    Container::builder()
        .create_from_str(str)?
        .build()
        .delete()
        .await?;
    Ok(())
}

pub async fn copy_to_clipboard(str: String) -> BazaR<()> {
    Container::builder()
        .create_from_str(str)?
        .build()
        .copy_to_clipboard(crate::TTL_SECONDS)
        .await?;
    Ok(())
}

pub async fn from_stdin(str: String) -> BazaR<()> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .or_raise(|| crate::error::Error::Message("Failed to read from stdin".into()))?;
    add(str, Some(input)).await
}

pub async fn search(str: String) -> BazaR<()> {
    storage::search(str).await?;
    Ok(())
}
