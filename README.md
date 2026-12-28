# Lapiz

Port of [SiraUtil's](https://github.com/Auros/SiraUtil) features to Quest.

### What is Lapiz?

Lapiz is a library that abstracts the more difficult and tedious parts of [Zenject](https://github.com/modesttree/Zenject) away from you, making your life easier. The goal of Lapiz is to make features more accessible, and have Dependency Injection more a staple feature of Quest Beat Saber mods.

### I got this installed... Do I need it?

Probably! There might be mods that require it and uses its providers or its features to make their mod work!

## Building

Use QPM2, CMake, Ninja and the Android NDK specified in `qpm2.json`.

```sh
qpm2 ndk resolve
qpm2 restore
qpm2 qmod zip
```

The release package is `Lapiz.qmod`. Run `qpm2 s tests` to package the existing on-device tests separately.

## For Developers

Zenject can be tedious to do in C++, especially if you don't know how to do this stuff. If you need help, please do send a message in #quest-mod-dev in [BSMG](discord.gg/beatsabermods) and I will get back to you as soon as I'm able.

Add Lapiz as a direct QPM2 dependency along with beatsaber-hook, bs-cordl and custom-types. In `late_load()`, initialize IL2CPP, register your custom types, then tell Lapiz to install `MenuInstaller` when the menu loads.

```cpp
#include "beatsaber-hook/api.hpp"
#include "custom-types/macros.hpp"
#include "custom-types/register.hpp"
#include "lapiz/zenject/Zenjector.hpp"
#include "lapiz/zenject/Location.hpp"
#include "Zenject/Installer.hpp"

DECLARE_CLASS_CODEGEN(Example, MenuInstaller, ::Zenject::Installer) {
    DECLARE_OVERRIDE_METHOD_MATCH(void, InstallBindings, &::Zenject::InstallerBase::InstallBindings);
    DECLARE_DEFAULT_CTOR();
};

DEFINE_TYPE(Example, MenuInstaller);

void Example::MenuInstaller::InstallBindings() {
    auto container = get_Container();
    // Add your menu bindings here.
}

extern "C" __attribute__((visibility("default"))) void late_load() {
    i2c::functions::initialize();
    custom_types::Register::AutoRegister();
    auto zenjector = Lapiz::Zenject::Zenjector::Get();
    zenjector->Install<Example::MenuInstaller*>(Lapiz::Zenject::Location::Menu);
}
```

For a small binding, omit the `MenuInstaller` class and replace the `Install` call in `late_load()` with a callback.

```cpp
zenjector->Install(Lapiz::Zenject::Location::Menu, [](::Zenject::DiContainer* container) {
    // Add your menu bindings here.
});
```

Do note that this is very much preliminary documentation, and that more in-depth docs will come as a part of the final release.

### Rust

Rust bindings live in [`rust/`](rust/README.md), built on a C API that `liblapiz.so` exports ([`shared/capi/lapiz_c.h`](shared/capi/lapiz_c.h)):

```toml
lapiz_rs = { git = "https://github.com/raineaeternal/lapiz" }
```

## Contributing?

Fork the repo, make your changes and Pull Request it!

Follow [the contributing guidelines found here](/CONTRIBUTING.md)

## Credits

 - [Dan Rouse](https://github.com/danrouse)'s original implementation of zenject has helped a ton: [bsq-zenject](https://github.com/danrouse/bsq-zenjeqt/blob/master/src/hooks.cpp)
