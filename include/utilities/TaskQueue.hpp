#pragma once

#include <mutex>
#include <optional>
#include <utility>
#include <vector>

#include "capi/lapiz_c.h"

// Work that mods run on the main thread. It stays opaque: each mod has its own
// language runtime, so mods can share a queue but not what is inside the work.
// Nothing here uses il2cpp.
namespace Lapiz::Utilities {
    // Owns a LapizRunnable, and calls exactly one of its functions.
    class Runnable {
    public:
        explicit Runnable(LapizRunnable raw) : raw(raw) {}
        Runnable(Runnable&& other) noexcept : raw(std::exchange(other.raw, {})) {}
        Runnable& operator=(Runnable&& other) noexcept {
            std::swap(raw, other.raw);
            return *this;
        }
        ~Runnable() {
            if (raw.drop) raw.drop(raw.user_data);
        }

        void Run() && {
            auto owned = std::exchange(raw, {});
            if (owned.run) owned.run(owned.user_data);
        }

    private:
        LapizRunnable raw;
    };

    // What an executor runs on the next frame. Any thread may push.
    class TaskQueue {
    public:
        // Drops `runnable` if the queue is closed.
        void Push(Runnable runnable);
        // Runs what was queued when the frame began. What that queues waits for the
        // next frame, so work that queues itself cannot stall the game.
        void Run();
        // Drops what is queued, and everything pushed later.
        void Close();

    private:
        std::mutex lock;
        std::optional<std::vector<Runnable>> ready{std::in_place};
    };

    // A moment in the frame, and what waits for it.
    class FrameStep {
    public:
        void Wait(Runnable runnable);
        // Runs what was waiting, and then the work it pushed to any TaskQueue, instead
        // of leaving that for the next frame. Main thread only.
        void Run();

    private:
        std::mutex lock;
        std::vector<Runnable> waiting;
    };
}
