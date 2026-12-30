#include "Handover.h"

Handover *handover()
{
    static Handover instance;
    return &instance;
}
