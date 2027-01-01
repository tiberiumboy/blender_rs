#![cfg(not(doctest))]
/*
Developer blog:

Spending time on replacing xml-rpc-rs due to maintainers not willing to replace rouille plugin that supports this implementations.
I would instead incorporate the functionality of XML-RPC protocol myself instead of relying third party packages.
Reading the wikipedia - https://en.wikipedia.org/wiki/XML-RPC#Usage - xml-rpc is done via simple http server.

Currently, there is no error handling situation from blender side of things. If blender crash, we will resume the rest of the code in attempt to parse the data.
    This will eventually lead to a program crash because we couldn't parse the information we expect from stdout.
    TODO: How can I stream this data better?

- As of Blender 4.2 - they introduced BLENDER_EEVEE_NEXT as a replacement to BLENDER_EEVEE.
    Will need to make sure I pass in the correct enum for version 4.2 and above.

- Spoke to Sheepit - another "Intranet" distribution render service (Closed source)
    - In order to get Render preview window, there needs to be a GPU context to attach to.
        Otherwise, we'll have to wait for the render to complete the process before sending the image back to the user.
    - They mention to enforce compute methods, do not mix cpu and gpu. (Why?)

Advantage:
- can support M-series ARM processor.
- Original tool Doesn't composite video for you - We can make ffmpeg wrapper? - This will be a feature but not in this level of implementation.
- LogicReinc uses JSON to load batch file - difficult to adjust frame(s) after job sent.
    I'm creating an IPC between this program and python to ask next frame. To improve actions over blender.

Disadvantage:
- Currently rely on python script to do custom render within blender.
    No interops/additional cli commands other than interops through bpy (blender python) package
    Instead of using JSON to send configuration to python/blender, we're using IPC to control next frame/batch to render(s).
    Currently using Command::Process to invoke commands to blender. Would like to see if there's public API or .dll to interface into.

Challenges:
    Blender support tileX/Y, but gluing the image together is a new challenge - a 64K 24bits image would consume about 3Gb, and size exponentially grow from there.
    Have a look into NIP2 to stitch large images together - https://github.com/libvips/nip2
        TODO: Find a way to glue image async by image to image, buffer to buffer, flush out each image before loading new image and hold nothing in memory, store it all on disk instead.

WARN:
    From LogicReinc FAQ's:
        Q: Render fails due to Gdip
        A: You're running Linux or Mac but did not install libgdiplus and libc6-dev,
            install these and you should be good.

        Q:Render fails on Linux
        A:You may not have the required blender system dependencies. Easiest way to cover them all is to just run `apt-get install blender` to fetch them all.
            (It does not have to be an up2date blender package, its just for dependencies)

    Q: My Blendfile requires special addons to be active while rendering, can I add these?
    A: Blendfarm has its own versions of Blender in the BlenderData directory, and it runs
        these versions always in factory startup, thus without any added addons. This is done
        on purpose to make sure the environment is not altered. Most addons don't have to be
        active during rendering as they generate geometry etc. If you really need this, make
        an issue and I see what I can do. However do realise that this may make the workflow
        less smooth. (As you may need to set up these plugins for every Blender version instead
        of just letting BlendFarm do all the work.
    */

#[cfg(feature = "manager")]
pub use crate::manager::{Manager, ManagerError};
use crate::models::event::BlenderEvent;
pub use crate::models::{args::Args, blender_config::BlenderConfig};
pub use crate::state::{idle::Idle, process::Process};
pub use crate::utils::get_blend_config_from_local;
use crate::utils::get_config_folder_path;
use parking_lot::Mutex;
use regex::Regex;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hasher};
use std::io::Error as IoError;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Command, Output, Stdio};
use std::sync::{Arc, LazyLock};
use std::{fmt::Display, fs, io::BufReader, num::ParseIntError};

pub type Frame = i32;

// TODO: this is ugly, and I want to get rid of this. How can I improve this?
// Backstory: Win and linux can be invoked via their direct app link. However, MacOS .app is just a bundle, which contains the executable inside.
// To run process::Command, I must properly reference the executable path inside the blender.app on MacOS, using the hardcoded path below.
#[cfg(target_os = "macos")]
pub(crate) const MACOS_PATH: &str = "Contents/MacOS/Blender";

#[derive(Debug)]
pub enum BlenderError {
    ExecutableInvalid,
    ExecutableNotFound(PathBuf),
    InvalidFile(String),
    RenderError(String),
    PythonError(String),
    ServiceOffline,
    ParseInt(ParseIntError),
    IoError(std::io::Error),
}

impl Display for BlenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlenderError::ExecutableInvalid => f.write_str("Executable invalid"),
            BlenderError::ExecutableNotFound(path_buf) => {
                f.write_str(&format!("Executable not found at {:?}", path_buf))
            }
            BlenderError::InvalidFile(file_name) => {
                f.write_str(&format!("Invalid file: {file_name}"))
            }
            BlenderError::RenderError(message) => f.write_str(&format!("Render error: {message}")),
            BlenderError::PythonError(message) => f.write_str(&format!("Python error: {message}")),
            BlenderError::ServiceOffline => f.write_str("Service offline"),
            BlenderError::ParseInt(parse_int_error) => f.write_str(&parse_int_error.to_string()),
            BlenderError::IoError(io_error) => f.write_str(&io_error.to_string()),
        }
    }
}

// TODO: Make Blender deserialize/serialize this data instead.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlenderData {
    /// Path to blender executable on the system.
    executable: PathBuf,
    /// Version of blender installed on the system.
    version: Version,
}

impl BlenderData {
    fn new(executable: PathBuf, version: Version) -> BlenderData {
        BlenderData {
            executable,
            version,
        }
    }

    pub fn from(path: impl AsRef<Path>) -> Result<BlenderData, BlenderError> {
        let blender = Blender::from_executable(&path)?;
        Ok(BlenderData::new(
            path.as_ref().to_path_buf(),
            blender.get_version().to_owned(),
        ))
    }

    pub fn get_executable(&self) -> &PathBuf {
        &self.executable
    }

    pub fn get_version(&self) -> &Version {
        &self.version
    }
}

// [Note] In the sense of PartialOrd, Ord - Blender's executable would not matter if the version is identical.
/// Blender structure is to hold path to executable and version of blender installed.
/// At the top level, we will also provide phase of which Blender is currently in.
/// If it's Idle, it's ready to be used to render a scene. If it's in process, it means that Blender is actively rendering the scene.
/// This is the wrapper to interface with the actual blender program.
#[derive(Debug, Clone)]
pub struct Blender<State = Idle> {
    data: BlenderData,
    #[allow(dead_code)]
    process: Option<Arc<Mutex<Process>>>,
    /// Controls the nature of the application running.
    state: PhantomData<State>,
}

impl Blender {
    // *filter out any major version 3 or below. We will not be supporting legacy blender at the moment.
    const MIN_MAJOR_VERSION: u64 = 3;
    // God forbid that we'd live this long to see Blender 20 or something else...
    const MAX_MAJOR_VERSION: u64 = 20;
    // reasonable upperbound for minor version
    const MAX_MINOR_VERSION: u64 = 128;

    #[inline]
    fn handle_parse(value: &str) -> Result<u64, BlenderError> {
        value.parse().map_err(BlenderError::ParseInt)
    }

    fn validate_version(major: u64, minor: u64, patch: u64) -> Option<Version> {
        if major <= Self::MIN_MAJOR_VERSION || major > Self::MAX_MAJOR_VERSION {
            return None;
        }

        if minor >= Self::MAX_MINOR_VERSION {
            return None;
        }

        Some(Version::new(major, minor, patch))
    }

    // Adding rules to provide valid version schema for Blender software and this product controls
    #[cfg(feature = "manager")]
    pub(crate) fn parse_partial_version(
        major: &str,
        minor: &str,
        patch: Option<&str>,
    ) -> Option<Version> {
        if major.trim().is_empty() || minor.trim().is_empty() {
            return None;
        }
        use crate::utils::log_errors;

        let major: u64 = match major.parse() {
            Ok(v) => v,
            Err(e) if log_errors() => {
                eprintln!("Unable to parse version major number! {e:?}");
                return None;
            }
            _ => return None,
        };

        let minor: u64 = match minor.parse() {
            Ok(v) => v,
            Err(e) => {
                if log_errors() {
                    eprintln!("Unable to parse version minor number! {e:?}");
                }
                return None;
            }
        };

        match patch.map(|p| p.parse::<u64>()) {
            Some(Err(e)) if log_errors() => {
                eprintln!("Unable to parse version patch number! {e:?}");
                None
            }
            Some(Err(_)) => None,
            Some(Ok(patch_number)) => Self::validate_version(major, minor, patch_number),
            _ => Self::validate_version(major, minor, 0),
        }
    }

    /// Return the executable path to blender (Entry point for CLI)
    pub fn get_executable(&self) -> &Path {
        &self.data.executable
    }

    /// Return validated Blender Version
    pub fn get_version(&self) -> &Version {
        &self.data.version
    }

    /// Create a new blender struct from executable path. This function will fetch the version of blender by invoking -v command.
    /// Otherwise, if Blender is not install, or a version is not found, an error will throw
    ///
    /// # Error
    ///
    /// * InvalidData - executable path do not exist, or is invalid. Please verify that the executable path is correct and leads to the actual executable.
    /// *
    /// # Examples
    /// ```
    /// use blender::Blender;
    /// let blender = ComputerGraphicsProgram<Blender>::from_executable(Pathbuf::from("../examples/")).unwrap();
    /// ```
    pub fn from_executable(executable: impl AsRef<Path>) -> Result<Blender<Idle>, BlenderError> {
        Blender::<Idle>::check_version(executable)
    }
}

impl Blender<Idle> {
    /// Used to verify the integrity of the python file we rely on invoking the blender jobs.
    fn calculate_checksum(input: &[u8]) -> u64 {
        let mut hash = DefaultHasher::new();
        for bit in input {
            hash.write_u8(*bit);
        }
        hash.finish()
    }

    fn write_script_to_storage(path: impl AsRef<Path>, data: &[u8]) -> Result<(), IoError> {
        // To resolve TOCTOU errors - we first save this to a tmp file by renaming the extension.
        // Eventually we'll have to change this to utilize network chunks.
        // Greatly optimize the speed to download and save to storage.
        let mut tmp = path.as_ref().to_path_buf();
        tmp.set_extension("tmp");
        fs::write(&tmp, data)?;
        fs::rename(tmp, &path)?;
        Ok(())
    }

    fn verify_checksum(path: impl AsRef<Path>, data: &[u8]) -> Result<(), BlenderError> {
        let content = fs::read(&path).map_err(BlenderError::IoError)?;

        let source = Self::calculate_checksum(data);
        let target = Self::calculate_checksum(&content);

        if source.ne(&target) {
            Self::write_script_to_storage(path, data).map_err(BlenderError::IoError)?;
        }
        Ok(())
    }

    /// Generate a desirable path for the python script
    fn generate_script_path() -> Result<PathBuf, BlenderError> {
        Ok(get_config_folder_path()
            .map_err(BlenderError::IoError)?
            .join("render.py"))
    }

    /// desire location to load blender python script file from. This is also used to verify checksums.
    fn get_script_path() -> Result<PathBuf, BlenderError> {
        let script_path = Self::generate_script_path()?;
        let data = include_bytes!("./render.py");
        // design to ensure the python script is up to date and matches with this BlendFarm internal script version.
        // This is to prevent unauthorized script changes made by clients.
        if script_path.exists() {
            Self::verify_checksum(&script_path, data)?;
        } else {
            Self::write_script_to_storage(&script_path, data).map_err(BlenderError::IoError)?;
        }
        Ok(script_path)
    }

    /// Invoke blender with the provided arguments.
    fn invoke(&self, args: Args) -> Result<BufReader<ChildStdout>, BlenderError> {
        let col = &args.generate_arg_command(Self::get_script_path()?)?;
        let stdout = Command::new(self.get_executable())
            .args(col)
            .stdout(Stdio::piped())
            .spawn()
            .map_err(BlenderError::IoError)?
            .stdout
            .ok_or(BlenderError::RenderError(
                "Unable to retrieve std output!".to_owned(),
            ))?;

        Ok(BufReader::new(stdout))
    }

    // TODO: Investigate and see if this is still used? I'm not quite sure where this is used?
    #[allow(dead_code)]
    fn serialize(data: BlenderData) -> Result<Blender<Idle>, IoError> {
        // first - check and see if the data is valid.

        Ok(Blender {
            data,
            process: None,
            state: PhantomData::<Idle>,
        })
    }

    /// Render one frame - can we make the assumption that ProjectFile may have configuration predefined Or is that just a system global setting to apply on?
    /// # Examples
    /// ```
    /// use blender::Blender;
    /// use blender::args::Args;
    /// let blender = Blender::from_executable("path/to/blender").unwrap();
    /// let args = Args::new(PathBuf::from("path/to/project.blend"), PathBuf::from("path/to/output.png"));
    /// let final_output = blender.render(&args).unwrap();
    /// ```
    // so instead of just returning the string of render result or blender error, we'll simply use the single producer to produce result from this class.
    // issue here is that we need to lock thread. If we are rendering, we need to be able to call abort.
    pub fn render(self, args: Args) -> Result<Blender<Process>, BlenderError> {
        let start_frame = args.start;
        // I received a No such file or directory error here?
        let child_proc = self.invoke(args)?;
        let process = Process::new(child_proc, start_frame);
        let container = Arc::new(Mutex::new(process));
        let process = Some(container);

        Ok(Blender::<Process> {
            data: self.data,
            process,
            state: PhantomData::<Process>,
        })
    }
}

impl From<Blender> for BlenderData {
    fn from(value: Blender) -> Self {
        value.data
    }
}

impl Blender<Process> {
    pub fn cancel(self) -> Result<Blender<Idle>, BlenderError> {
        // TODO: send signal to stop blender and return to idle state.
        Ok(Blender::<Idle> {
            data: self.data,
            process: None,
            state: PhantomData::<Idle>,
        })
    }

    pub fn read(&mut self) -> Option<BlenderEvent> {
        self.process.take()?.lock().read()
    }
}

/* Private method impl */
impl<State> Blender<State> {
    /// Parse standard output into version from running program's version arguments.
    ///
    /// # Errors
    /// * ExecutableInvalid - Invalid executable, unable to find version number, or data read from executable is malformed.
    /// * ParseInt - Unable to parse blender version explicitly.
    fn parse_version_from_stdout(output: Output) -> Result<Version, BlenderError> {
        static VERSION_REGEX: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"Blender (?<major>[0-9]).(?<minor>[0-9]).(?<patch>[0-9])").unwrap()
        });

        let stdout =
            String::from_utf8(output.stdout).map_err(|_| BlenderError::ExecutableInvalid)?;
        // .expect("Should be able to read string content from running this program!");

        let (major, minor, patch) = match VERSION_REGEX.captures(&stdout) {
            Some(cap) => {
                let (_, [major, minor, patch]) = cap.extract();
                (
                    Blender::handle_parse(major)?,
                    Blender::handle_parse(minor)?,
                    Blender::handle_parse(patch)?,
                )
            }
            None => {
                eprintln!("Found no regex matches! {stdout:?}");
                return Err(BlenderError::ExecutableInvalid);
            }
        };

        Ok(Version::new(major, minor, patch))
    }

    /// Obtain the version by invoking version command to blender directly.
    /// This function will invoke the -(-v)ersion command to retrieve blender version information.
    /// This validate two things,
    /// 1: Blender's internal version is reliable
    /// 2: Executable is functional and operational
    /// Otherwise, return an error that we were unable to verify this custom blender integrity.
    ///
    /// # Errors
    /// * ExecutableNotFound - Executable in path could not be found - Verify the path provided exist and not compressed
    /// * ExecutableInvalid - Invalid executable, unable to find version number, or data read from executable is malformed
    /// * InvalidData - Executable is invalid.
    /// * IoErrors - Error generated by IO library. Mostly permission issue
    /// * ParseInt - Unable to parse blender version properly (Which should be infallible?)
    ///
    /// This error also serves where the executable is unable to provide the blender version.
    fn check_version(executable_path: impl AsRef<Path>) -> Result<Blender<Idle>, BlenderError> {
        // check and verify that the executable exist.
        // first line for validating blender executable.
        let exec_path = executable_path.as_ref();

        // path must exist!
        if !exec_path.exists() {
            return Err(BlenderError::ExecutableNotFound(exec_path.into()));
        }

        // macOS is special. To invoke the blender application, I need to navigate inside Blender.app, which is an app bundle that contains stuff to run blender.
        // Command::Process needs to access the content inside app bundle to perform the operation correctly.
        // To do this - I need to append additional path args to correctly invoke the right application for this to work.
        #[cfg(target_os = "macos")]
        let exec_path = if !&exec_path.ends_with(MACOS_PATH) {
            &exec_path.join(MACOS_PATH)
        } else {
            exec_path
        };

        let output = Command::new(exec_path)
            .arg("-v")
            .output()
            .map_err(BlenderError::IoError)?;

        let version = Self::parse_version_from_stdout(output)?;
        let data = BlenderData::new(exec_path.to_path_buf(), version);
        Ok(Blender::<Idle> {
            data,
            process: None,
            state: PhantomData::<Idle>,
        })
    }

    // the difference between this function and getting executable are
    // a) MacOs is special. Executable reference a path inside app bundle.
    // b) This returns valid dir location to open to for user to look at from file POV
    // TODO: Remove all of this unwrap nightmare.
    pub fn get_relative_path(&self) -> &Path {
        if cfg!(target_os = "macos") {
            self.data
                .executable
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
        } else {
            self.data.executable.parent().unwrap()
        }
    }
}

impl<State> PartialEq for Blender<State> {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data && self.state == other.state
    }
}

impl<State> Eq for Blender<State> {}

impl<State> PartialOrd for Blender<State> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

// Overload to omit path ordering. Order by Version instead.
impl<State> Ord for Blender<State> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.data.version.cmp(&other.data.version)
    }
}

impl<State> Serialize for Blender<State> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.data.serialize(serializer)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{cmp::Ordering, fs::File, io::Write};

    use super::*;
    #[cfg(target_os = "macos")]
    use crate::blender::MACOS_PATH;

    pub(crate) fn mock_blender_data(path: Option<PathBuf>, version: Version) -> BlenderData {
        BlenderData::new(path.unwrap_or_default(), version)
    }

    // must be accessible within crate for unit test purposes.
    pub(crate) fn mock_blender(path: Option<PathBuf>, version: Version) -> Blender<Idle> {
        let executable = path.unwrap_or_default();
        let data = BlenderData {
            executable,
            version,
        };
        Blender {
            data,
            process: None,
            state: PhantomData::<Idle>,
        }
    }

    /*
    use blend::Instance;

    // this is used to read and preview raw values from blendfile in cli friendly view mode
    fn explore_value<'a>(obj: &Instance<'a>) {
        use blend::parsers::field::FieldInfo;

        for i in &obj.fields {
            match i.1.is_primitive {
                true => match i.1.info {
                    FieldInfo::Value => {
                        match i.1.type_name.as_str() {
                            "int" => {
                                println!("{}: {} = {} ", i.0, i.1.type_name, &obj.get_i32(i.0));
                            }
                            "short" => {
                                println!("{}: {} = {} ", i.0, i.1.type_name, &obj.get_u16(i.0));
                            }
                            "char" => {
                                println!("{}: {} = {} ", i.0, i.1.type_name, &obj.get_string(i.0));
                            }
                            "float" => {
                                println!("{}: {} = {}", i.0, i.1.type_name, &obj.get_f32(i.0));
                            }
                            "uint64_t" => {
                                println!("{}: {} = {}", i.0, i.1.type_name, &obj.get_u64(i.0));
                            }
                            _ => println!("Unhandle value for {} | {}", i.1.type_name, i.0),
                        };
                    }
                    FieldInfo::ValueArray { .. } => match i.1.type_name.as_str() {
                        "char" => {
                            println!("{}: String = {}", i.0, &obj.get_string(i.0));
                        }
                        "float" => {
                            println!("{}: vec<f32> = {:?}", i.0, &obj.get_f32_vec(i.0));
                        }
                        _ => {
                            println!("Unhandle Value Array for {} | {}", i.1.type_name, i.0)
                        }
                    },
                    _ => {
                        println!("Unhandle: {} | {} ", i.0, i.1.type_name)
                    }
                },
                false => {
                    println!("{}: TYPE = {}", i.0, i.1.type_name);
                }
            }
        }
    }
    */

    // TODO: Issue with TOCTOU.
    #[test]
    fn ensure_verify_checksum_overwrite_unmatched_checksum() {
        let mut fake_file = tempfile::NamedTempFile::new().expect("Must have a temp file!");
        let _ = fake_file
            .write(b"Test")
            .expect("Must be able to write to data!");

        let script_path = fake_file.path();
        // Blender::write_script_to_storage(&script_path, )
        // .expect("Must be able to create files for unit test purposes");

        let original_checksum = Blender::calculate_checksum(
            &fs::read(script_path)
                .expect("Should be able to read the file!")
                .to_vec(),
        );

        let data = include_bytes!("./render.py");
        let result = Blender::verify_checksum(script_path, data);
        assert!(result.is_ok());

        let content = &fs::read(script_path)
            .expect("Should be able to read the file!")
            .to_vec();

        assert_ne!(Blender::calculate_checksum(content), original_checksum)
    }

    #[test]
    fn ensure_get_script_path_generates_script_if_non_existing() {
        let script_path = Blender::generate_script_path();
        assert!(script_path.is_ok());
        let script_path = script_path.unwrap();

        if script_path.exists() {
            fs::remove_file(&script_path)
                .expect("Must be able to remove script file for unit test");
        }
        let result = Blender::get_script_path();

        assert!(result.is_ok());
        assert!(script_path.exists());
    }

    #[test]
    fn assure_invalid_executable_path_returns_executable_not_found() {
        let result = Blender::<Idle>::check_version(PathBuf::new());
        assert!(result.is_err()); // Should be BlenderError::ExecutableNotFound
    }

    #[test]
    fn assure_fake_executable_path_returns_io_error() {
        let fake_blender_file =
            fs::canonicalize("./").expect("Must be able to resolve absolute path");

        let fake_blender_file = fake_blender_file.join("blender");

        // creates a fake blender executable (Will throw an error; unable to execute command)
        File::create(fake_blender_file.clone())
            .expect("Must be able to create temp blender executable for unit test purpose");

        let result = Blender::<Idle>::check_version(fake_blender_file.clone());
        assert!(result.is_err()); // Should be BlenderError::IoError

        // cleanup
        fs::remove_file(fake_blender_file)
            .expect("Unable to cleanup temp blender executable from unit test!");
    }

    #[test]
    fn assure_blender_match_version_succeed() {
        // https://download.blender.org/release/Blender4.0/
        let lvalue = mock_blender(None, Version::new(4, 0, 1));
        let rvalue = mock_blender(None, Version::new(4, 0, 1));
        assert!(&lvalue.eq(&rvalue));

        // older version, lvalue should be greater.
        let rvalue = mock_blender(None, Version::new(3, 6, 9));
        assert!(&lvalue.gt(&rvalue));

        // newer patch, lvalue should be less than.
        let rvalue = mock_blender(None, Version::new(4, 0, 2));
        assert!(&lvalue.lt(&rvalue));
    }

    #[test]
    fn assure_get_script_path_succeed() {
        let path = Blender::get_script_path();
        assert!(path.is_ok_and(|p| p.exists() && p.is_file()));
    }

    #[test]
    fn assure_order_works() {
        let newer = Version::new(4, 3, 4);
        let older = Version::new(4, 2, 4);
        let mut list = [
            mock_blender(None, newer.clone()),
            mock_blender(None, older.clone()),
        ];
        list.sort();
        assert_eq!(list[0].get_version(), &older);
        assert_eq!(list[1].get_version(), &newer);

        assert_eq!(newer.cmp(&older), Ordering::Greater);
    }

    #[test]
    fn assure_handle_parse_succeed() {
        let expect = 4;
        let value = expect.to_string();
        let parse = Blender::handle_parse(&value);
        assert!(parse.is_ok());
        assert_eq!(parse.unwrap(), expect);

        let value = "A";
        let parse = Blender::handle_parse(value);
        assert!(parse.is_err());
    }

    #[test]
    fn assure_display_blender_error_succeed() {
        assert_eq!(
            "Service offline",
            format!("{}", BlenderError::ServiceOffline)
        );
        // test invalid executable
        assert_eq!(
            "Executable invalid",
            format!("{}", BlenderError::ExecutableInvalid)
        );
        let path = PathBuf::new();
        assert_eq!(
            format!("Executable not found at {:?}", path),
            format!("{}", BlenderError::ExecutableNotFound(path))
        );

        let file_name = "test.txt";
        assert_eq!(
            format!("Invalid file: {file_name}"),
            format!("{}", BlenderError::InvalidFile(file_name.to_owned()))
        );

        let parse_int_error: ParseIntError = "a".parse::<i32>().expect_err("Should fail to parse");
        assert_eq!(
            parse_int_error.to_string(),
            format!("{}", BlenderError::ParseInt(parse_int_error))
        );

        let io_error = std::io::Error::new(std::io::ErrorKind::NotFound, "Not found - unit test");
        assert_eq!(
            io_error.to_string(),
            format!("{}", BlenderError::IoError(io_error))
        );

        let message = "";
        assert_eq!(
            format!("Render error: {message}"),
            format!("{}", BlenderError::RenderError(message.to_owned()))
        );
        assert_eq!(
            format!("Python error: {message}"),
            format!("{}", BlenderError::PythonError(message.to_owned()))
        );
    }

    #[test]
    fn assure_check_sum_succeed() {
        let a = "test";
        let b = "t3st";
        let a_value = Blender::calculate_checksum(a.as_bytes());
        let b_value = Blender::calculate_checksum(b.as_bytes());
        assert_ne!(a_value, b_value);

        assert_eq!(a_value, Blender::calculate_checksum(a.as_bytes()));
        assert_eq!(a_value, 16183295663280961421);

        assert_eq!(b_value, Blender::calculate_checksum(b.as_bytes()));
        assert_eq!(b_value, 10932941976625646637);
    }

    #[cfg(target_os = "macos")]
    fn generate_executable_path() -> PathBuf {
        PathBuf::from("./blender4.0/blender").join(MACOS_PATH)
    }

    #[cfg(target_os = "linux")]
    fn generate_executable_path() -> PathBuf {
        PathBuf::from("./blender4.0/blender")
    }

    #[cfg(target_os = "windows")]
    fn generate_executable_path() -> PathBuf {
        PathBuf::from("./blender4.0/blender.exe")
    }

    #[test]
    fn assure_get_relative_path_succeed() {
        let executable = generate_executable_path();
        let version = Version::new(4, 0, 0);
        let blender = mock_blender(Some(executable.clone()), version);

        let path = blender.get_relative_path();
        let mut expected = executable.parent().expect("Should return ./blender4.0/");
        if cfg!(target_os = "macos") {
            expected = expected
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap();
        }
        assert_eq!(path, expected);
    }

    #[test]
    #[cfg(feature = "manager")]
    fn assure_valid_version_response() {
        // assure successful result
        let version = Blender::parse_partial_version("4", "3", None);
        assert!(version.is_some());
        // dropping blender support for anything below 3.
        let version = Blender::parse_partial_version("3", "0", Some("0"));
        assert!(version.is_none());
        // God forbid I live this long to see this version sematics.
        let version = Blender::parse_partial_version("999", "999", Some("999"));
        assert!(version.is_none());

        // if the value is below than 3 - return none, as we do not support blender 3.0 versions and below
        let version = Blender::parse_partial_version("2", "0", None);
        assert!(version.is_none());
        let version = Blender::parse_partial_version("1", "0", None);
        assert!(version.is_none());

        let version = Blender::parse_partial_version("4", "A", None);
        assert!(version.is_none());

        let version = Blender::parse_partial_version("4", "0", Some("B"));
        assert!(version.is_none());
    }

    // Test cases to ensure new behavior works:
    #[test]
    fn parse_partial_version_empty_string() {
        assert!(Blender::parse_partial_version("", "0", None).is_none());
    }

    #[test]
    fn parse_partial_version_whitespace_only() {
        assert!(Blender::parse_partial_version("   ", "2", None).is_none());
    }

    #[test]
    fn parse_partial_version_out_of_range_major() {
        assert!(Blender::parse_partial_version("9999", "0", None).is_none());
    }

    #[test]
    fn parse_partial_version_valid_input() {
        let result = Blender::parse_partial_version("4", "2", Some("3"));
        assert!(result.is_some_and(|m| m.major.eq(&4)));
    }
}
