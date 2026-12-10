//! Roles and permissions. Every privileged operation in `Core` calls
//! `require(Permission)`, so checks live in the backend, not the UI.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Owner,
    Manager,
    Staff,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Manager => "manager",
            Role::Staff => "staff",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "owner" => Some(Role::Owner),
            "manager" => Some(Role::Manager),
            "staff" => Some(Role::Staff),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    // Counter
    Billing,
    CustomerLookup,
    CustomerAdd,
    // Management
    EditCatalog,
    ViewReports,
    CancelInvoice,
    MergeCustomers,
    // Owner only
    ManageUsers,
    ManageSecurity,
    ExportCustomers,
    EraseCustomer,
    ViewAuditLog,
    ManageTax,
    ManageBackups,
}

pub fn role_allows(role: Role, p: Permission) -> bool {
    use Permission::*;
    match role {
        Role::Owner => true,
        Role::Manager => matches!(
            p,
            Billing | CustomerLookup | CustomerAdd | EditCatalog | ViewReports | CancelInvoice
        ),
        Role::Staff => matches!(p, Billing | CustomerLookup | CustomerAdd),
    }
}

/// Permissions that additionally require a fresh PIN entry (sensitive screens).
pub fn needs_reauth(p: Permission) -> bool {
    use Permission::*;
    matches!(
        p,
        ManageUsers
            | ManageSecurity
            | ExportCustomers
            | EraseCustomer
            | ManageTax
            | ManageBackups
            | MergeCustomers
    )
}
