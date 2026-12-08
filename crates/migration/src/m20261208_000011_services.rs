use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Services {
    Table,
    Name,
    Policy,
    Via,
}

#[derive(DeriveIden)]
enum ServiceOrigins {
    Table,
    Service,
    Authority,
    Origin,
    Operations,
}

#[derive(DeriveIden)]
enum ServiceLeases {
    Table,
    Service,
    Thread,
    ExpiresAt,
    Remaining,
}

#[derive(DeriveIden)]
enum ServiceJournal {
    Table,
    Id,
    At,
    Thread,
    Service,
    Method,
    Host,
    Path,
    RequestBody,
    Status,
    ResponseBody,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    fn use_transaction(&self) -> Option<bool> {
        Some(true)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Services::Table)
                    .col(text(Services::Name).primary_key())
                    .col(text(Services::Policy))
                    .col(text(Services::Via))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(ServiceOrigins::Table)
                    .col(text(ServiceOrigins::Service))
                    .col(text(ServiceOrigins::Authority))
                    .col(text(ServiceOrigins::Origin))
                    .col(text_null(ServiceOrigins::Operations))
                    .primary_key(
                        Index::create()
                            .col(ServiceOrigins::Service)
                            .col(ServiceOrigins::Authority),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(ServiceOrigins::Table, ServiceOrigins::Service)
                            .to(Services::Table, Services::Name),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(ServiceLeases::Table)
                    .col(text(ServiceLeases::Service))
                    .col(big_integer(ServiceLeases::Thread))
                    .col(timestamp(ServiceLeases::ExpiresAt))
                    .col(big_integer(ServiceLeases::Remaining))
                    .primary_key(
                        Index::create()
                            .col(ServiceLeases::Service)
                            .col(ServiceLeases::Thread),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(ServiceLeases::Table, ServiceLeases::Service)
                            .to(Services::Table, Services::Name),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(ServiceJournal::Table)
                    .col(pk_auto(ServiceJournal::Id))
                    .col(timestamp(ServiceJournal::At))
                    .col(big_integer_null(ServiceJournal::Thread))
                    .col(text(ServiceJournal::Service))
                    .col(text(ServiceJournal::Method))
                    .col(text(ServiceJournal::Host))
                    .col(text(ServiceJournal::Path))
                    .col(text(ServiceJournal::RequestBody).default(""))
                    .col(integer_null(ServiceJournal::Status))
                    .col(text(ServiceJournal::ResponseBody).default(""))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("service_journal_service_at")
                    .table(ServiceJournal::Table)
                    .col(ServiceJournal::Service)
                    .col(ServiceJournal::At)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(ServiceJournal::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(ServiceLeases::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(ServiceOrigins::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Services::Table).to_owned())
            .await
    }
}
