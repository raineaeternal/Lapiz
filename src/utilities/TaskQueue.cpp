#include "utilities/TaskQueue.hpp"

namespace Lapiz::Utilities {
    // While FrameStep::Run runs what was waiting, where this thread's pushes go.
    static thread_local std::vector<Runnable>* woken = nullptr;

    // Work can push more work, or drop it, so these functions never call it while
    // holding the lock.

    void TaskQueue::Push(Runnable runnable) {
        // If the queue is closed, `runnable` is dropped after the lock is released:
        // parameters outlive locals.
        std::lock_guard guard(lock);
        if (ready) (woken ? *woken : *ready).push_back(std::move(runnable));
    }

    void TaskQueue::Run() {
        std::vector<Runnable> batch;
        {
            std::lock_guard guard(lock);
            if (ready) batch.swap(*ready);
        }
        for (auto& runnable : batch) std::move(runnable).Run();
    }

    void TaskQueue::Close() {
        std::optional<std::vector<Runnable>> dropped;
        std::lock_guard guard(lock);
        dropped.swap(ready);
    }

    void FrameStep::Wait(Runnable runnable) {
        std::lock_guard guard(lock);
        waiting.push_back(std::move(runnable));
    }

    void FrameStep::Run() {
        std::vector<Runnable> batch;
        {
            std::lock_guard guard(lock);
            batch.swap(waiting);
        }
        if (batch.empty()) return;

        std::vector<Runnable> pushed;
        woken = &pushed;
        for (auto& runnable : batch) std::move(runnable).Run();
        woken = nullptr;
        for (auto& runnable : pushed) std::move(runnable).Run();
    }
}
