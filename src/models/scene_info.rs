use std::{
    num::NonZero,
    path::{Path, PathBuf},
};

use blend::Blend;
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{
    blender::{BlenderError, Frame},
    models::{
        blender_scene::{BlenderScene, Camera, Sample, SceneName},
        border::Border,
        format::Format,
        peek_response::PeekResponse,
        render_setting::{FrameRate, RenderSetting},
    },
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneInfo {
    pub scenes: Vec<SceneName>,
    pub cameras: Vec<Camera>,
    pub frame_start: Frame,
    pub frame_end: Frame,
    render_width: i32,
    render_height: i32,
    fps: FrameRate,
    sample: Sample,
    output: PathBuf,
}

impl Default for SceneInfo {
    fn default() -> Self {
        let fps = NonZero::new(24).unwrap();
        let sample = NonZero::new(32).unwrap();
        Self {
            scenes: Default::default(),
            cameras: Default::default(),
            frame_start: Default::default(),
            frame_end: Default::default(),
            render_width: Default::default(),
            render_height: Default::default(),
            fps,
            sample,
            output: Default::default(),
        }
    }
}

impl SceneInfo {
    // Creating a private protected new function here
    #[allow(dead_code)]
    fn new(
        scenes: Vec<SceneName>,
        cameras: Vec<Camera>,
        frame_start: Frame,
        frame_end: Frame,
        render_width: i32,
        render_height: i32,
        fps: FrameRate,
        sample: Sample,
        output: impl AsRef<Path>,
    ) -> Self {
        SceneInfo {
            scenes,
            cameras,
            frame_start,
            frame_end,
            render_width,
            render_height,
            fps,
            sample,
            output: output.as_ref().to_path_buf(),
        }
    }

    pub fn selected_camera(&self) -> String {
        self.cameras.get(0).unwrap_or(&"".to_owned()).to_owned()
    }

    pub fn selected_scene(&self) -> String {
        self.scenes.get(0).unwrap_or(&"".to_owned()).to_owned()
    }

    pub fn process(blend: &Blend) -> Result<Self, BlenderError> {
        let default_framerate = NonZero::new(1).unwrap();
        let default_sample = NonZero::new(1).unwrap();
        let mut scene_info = Self::new(
            Vec::new(),
            Vec::new(),
            0,
            0,
            0,
            0,
            default_framerate,
            default_sample,
            PathBuf::new(),
        );
        // this denotes how many scene objects there are.
        for obj in blend.instances_with_code(*b"SC") {
            let scene = obj.get("id").get_string("name").replace("SC", ""); // not the correct name usage?
            let render = &obj.get("r"); // get render data

            // do need to make sure that the engine is correctly set?
            // self.engine = match render.get_string("engine") {
            //     x if x.contains("NEXT") => Engine::BLENDER_EEVEE_NEXT,
            //     x if x.contains("EEVEE") => Engine::BLENDER_EEVEE,
            //     x if x.contains("OPTIX") => Engine::OPTIX,
            //     _ => Engine::CYCLES,
            // };
            let sample = obj.get("eevee").get_i32("taa_render_samples");
            let sample = match NonZero::new(sample) {
                Some(sample) => sample,
                None => continue,
            };

            let fps = render.get_u16("frs_sec");
            let fps = match NonZero::new(fps) {
                Some(fps) => fps,
                None => continue,
            };

            scene_info.sample = sample;
            scene_info.render_width = render.get_i32("xsch");
            scene_info.render_height = render.get_i32("ysch");
            scene_info.frame_start = render.get_i32("sfra");
            scene_info.frame_end = render.get_i32("efra");
            scene_info.fps = fps;
            scene_info.output = render
                .get_string("pic")
                .parse::<PathBuf>()
                .map_err(|_| BlenderError::InvalidFile("Unable to parse \"pic\" info!".into()))?;

            let pic = render.get_string("pic");
            let output = Path::new(&pic);
            scene_info.output = output.to_owned();
            scene_info.scenes.push(scene);
        }

        for obj in blend.instances_with_code(*b"CA") {
            let camera = obj.get("id").get_string("name").replace("CA", "");
            scene_info.cameras.push(camera);
        }

        Ok(scene_info)
    }

    pub fn render_setting(self, format: Format, window: Border) -> RenderSetting {
        RenderSetting::new(
            self.output,
            self.render_width,
            self.render_height,
            self.sample,
            self.fps,
            format,
            window,
        )
    }

    pub(crate) fn peek_response(&self, version: Version) -> PeekResponse {
        let selected_scene = self.selected_scene();
        let selected_camera = self.selected_camera();
        // TODO: how/where do we get the format and window from?
        let format = Format::default();
        let window = Border::default();

        let render_setting: RenderSetting = self.clone().render_setting(format, window);
        let current = BlenderScene::new(selected_scene, selected_camera, render_setting);

        PeekResponse::new(
            version,
            self.frame_start,
            self.frame_end,
            self.cameras.clone(),
            self.scenes.clone(),
            current,
        )
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn mock_scene_info() -> SceneInfo {
        let mut default = SceneInfo::default();
        default.frame_start = 1;
        default.frame_end = 2;
        default.render_width = 1280;
        default.render_height = 720;
        default
    }

    #[test]
    fn ensure_default_succeed() {
        let default = SceneInfo::default();
        assert_eq!(default.frame_start, 0);
        assert_eq!(default.frame_end, 0);
        assert_eq!(default.cameras.iter().count(), 0);
        assert_eq!(default.scenes.iter().count(), 0);
    }
}
