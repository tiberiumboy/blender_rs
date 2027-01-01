use crate::blender::BlenderData;

pub(crate) mod bundle;
pub(crate) mod custom;
pub(crate) mod download_link;
pub(crate) mod downloaded;
pub(crate) mod package;

pub(crate) trait BlenderPath {
    fn get_blender(&self) -> Option<BlenderData>;
}
