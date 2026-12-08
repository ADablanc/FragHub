// Compiles the C++ bridge to RDKit (src/rdkit_native/shim.cc) and links it to the prebuilt RDKit
// libraries from conda-forge (packages librdkit-dev + libboost-headers).
//
// Conda environment folder: RDKIT_PREFIX variable, otherwise ~/rdkit_cpp
// (e.g. on Windows: mamba create -p C:\Users\<name>\rdkit_cpp -c conda-forge librdkit-dev libboost-headers).
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/rdkit_native/shim.cc");
    println!("cargo:rerun-if-changed=src/rdkit_native/shim.h");
    println!("cargo:rerun-if-env-changed=RDKIT_PREFIX");

    let prefix = match std::env::var("RDKIT_PREFIX") {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => {
            let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
            PathBuf::from(home).join("rdkit_cpp")
        }
    };
    let windows = std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows";
    // On Windows, conda puts headers and libraries in Library\
    let base = if windows { prefix.join("Library") } else { prefix.clone() };
    let include = base.join("include");
    if !include.join("rdkit").join("GraphMol").exists() {
        panic!(
            "RDKit C++ not found in {}.\n\
             Install it with: mamba create -p {} -c conda-forge librdkit-dev=2026.09.1 libboost-headers\n\
             or set its folder in the RDKIT_PREFIX variable.",
            prefix.display(), prefix.display()
        );
    }

    let mut b = cxx_build::bridge("src/rdkit_native/mod.rs");
    b.file("src/rdkit_native/shim.cc")
        .include(&include)
        .include(include.join("rdkit"))
        .std("c++20")
        .warnings(false);
    if windows {
        // RDKIT_DYN_LINK: import functions from the RDKit DLLs (__declspec(dllimport))
        // BOOST_ALL_NO_LIB: no automatic linking to Boost (the RDKit DLLs load their own)
        // /Zc:__cplusplus: MSVC reports its real C++ version
        b.flag("/EHsc").flag("/bigobj").flag("/Zc:__cplusplus").flag("/permissive-")
            .define("NOMINMAX", None).define("RDKIT_DYN_LINK", None).define("BOOST_ALL_NO_LIB", None);
    }
    b.compile("fraghub_rdkit_shim");

    let libdir = base.join("lib");
    println!("cargo:rustc-link-search=native={}", libdir.display());
    for lib in ["RDKitMolStandardize", "RDKitRDInchiLib", "RDKitDescriptors", "RDKitSmilesParse",
                "RDKitSubstructMatch", "RDKitGraphMol", "RDKitRDGeneral"] {
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
    if !windows {
        // Linux / macOS: library path embedded in the module (for development)
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", libdir.display());
    }
}
