/// Network locations the installer reads metadata from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub version_manifest: String,
    pub java_runtime_index: String,
    pub fabric_meta_base: String,
    pub resources_base: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            version_manifest: "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
                .to_owned(),
            java_runtime_index: "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json".to_owned(),
            fabric_meta_base: "https://meta.fabricmc.net".to_owned(),
            resources_base: "https://resources.download.minecraft.net".to_owned(),
        }
    }
}

impl Endpoints {
    /// URL of the Fabric Loader profile for a Minecraft version.
    pub fn fabric_loader_profile(&self, minecraft: &str, loader: &str) -> String {
        format!(
            "{}/v2/versions/loader/{minecraft}/{loader}/profile/json",
            self.fabric_meta_base.trim_end_matches('/')
        )
    }
}
